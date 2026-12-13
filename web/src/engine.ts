// Main-thread client of the wasm worker: typed calls, and automatic recovery after a crash.
import type { Calls, Op, Request, Response } from "./protocol";

/** An unexpected failure inside plungle (a bug), as opposed to a problem with the user's files. */
export class BugError extends Error {
  constructor(
    message: string,
    /** Operation that was running. */
    readonly op: Op,
    /** Recent console.error output from the worker (contains the Rust panic message, if any). */
    readonly consoleOutput: string[],
  ) {
    super(message);
    this.name = "BugError";
  }
}

/** The user cancelled a long operation; the worker was restarted. */
export class CancelledError extends Error {}

/** The user's files could not be read (for example, a file was deleted after being picked). */
export class InputReadError extends Error {}

interface Pending {
  op: Op;
  resolve: (value: never) => void;
  reject: (reason: Error) => void;
}

/** Why the worker (and with it the working copy) was discarded. */
export type SessionLoss = "crash" | "cancel";

export class Engine {
  private worker: Worker | null = null;
  private nextId = 1;
  private pending = new Map<number, Pending>();
  private hasSession = false;

  /**
   * Called when the worker is discarded while it held a working copy (a crash, or `cancel`). The
   * copy is gone: the page should tell the user and reopen its last autosave with `openJson`.
   * Fires after the outstanding calls have been rejected, at most once per lost session.
   */
  onSessionLost: ((reason: SessionLoss) => void) | null = null;

  /** Starts the worker on first use, so the wasm isn't fetched until needed. */
  private getWorker(): Worker {
    if (this.worker) return this.worker;
    const worker = new Worker(new URL("./worker.ts", import.meta.url), { type: "module" });
    worker.onmessage = (ev: MessageEvent<Response>) => this.onMessage(ev.data);
    // Loading the script or wasm failed (for example, offline before the first visit finished).
    worker.onerror = (ev) => this.crash(`The worker failed: ${ev.message || "unknown error"}`, []);
    worker.onmessageerror = () => this.crash("The worker sent an unreadable message.", []);
    this.worker = worker;
    return worker;
  }

  call<K extends Op>(op: K, args: Calls[K]["args"]): Promise<Calls[K]["result"]> {
    return new Promise((resolve, reject) => {
      const id = this.nextId++;
      const settle = (value: Calls[K]["result"]) => {
        // These calls install a session in the worker when their result carries an update.
        if ((op === "import" || op === "newEmpty" || op === "openJson") && (value as { update: unknown }).update) {
          this.hasSession = true;
        }
        resolve(value);
      };
      this.pending.set(id, { op, resolve: settle as (v: never) => void, reject });
      const request = { id, op, args } as Request;
      try {
        this.getWorker().postMessage(request);
      } catch (e) {
        this.pending.delete(id);
        reject(new BugError(String(e), op, []));
      }
    });
  }

  /** Stops whatever the worker is doing (by killing it) and fails outstanding calls. */
  cancel(): void {
    this.worker?.terminate();
    this.worker = null;
    for (const p of this.pending.values()) p.reject(new CancelledError("Cancelled."));
    this.pending.clear();
    this.loseSession("cancel");
  }

  private loseSession(reason: SessionLoss): void {
    if (!this.hasSession) return;
    this.hasSession = false;
    this.onSessionLost?.(reason);
  }

  private onMessage(response: Response): void {
    const pending = this.pending.get(response.id);
    if (!pending) return;
    this.pending.delete(response.id);
    if (response.ok) {
      pending.resolve(response.result as never);
    } else if (response.kind === "input") {
      pending.reject(new InputReadError(response.message));
    } else {
      // An unexpected exception is almost always a wasm trap; the instance is unusable after
      // that, so throw the worker away. The next call starts a fresh one.
      this.crash(response.message, response.console, pending);
    }
  }

  /** Discards the worker and fails every outstanding call with a BugError. */
  private crash(message: string, consoleOutput: string[], already?: Pending): void {
    this.worker?.terminate();
    this.worker = null;
    if (already) already.reject(new BugError(message, already.op, consoleOutput));
    for (const p of this.pending.values()) p.reject(new BugError(message, p.op, consoleOutput));
    this.pending.clear();
    this.loseSession("crash");
  }
}
