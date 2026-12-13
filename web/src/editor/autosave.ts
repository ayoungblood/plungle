// Autosave: after each change (debounced) the working copy is stored as plungle JSON in
// IndexedDB, together with its source name and the time (the page supplies the clock; the core
// never reads it). One record only. It never leaves the device. All storage access is wrapped so
// that a browser without storage (private window, quota) degrades to a warning before the page
// is closed with unsaved changes (R-WEB-07).
import type { SourceRecord } from "./store";

export interface SavedCopy {
  json: string;
  sourceName: string;
  /** Driver id the codeplug was read as, if any (for the default "check against"). */
  format: string | null;
  /** Milliseconds since the epoch, from the page's clock. */
  savedAt: number;
  /** Whether the copy had changes not yet saved or exported when it was stored. */
  unsaved: boolean;
  /** The original load and each merge; empty for a copy stored before sources were kept. */
  sources: SourceRecord[];
}

const DB_NAME = "plungle";
const STORE = "working-copy";
const KEY = "current";
const DEBOUNCE_MS = 1000;

/** Keeps the entries of a stored source list that have the expected shape (storage is not trusted). */
function readSources(value: unknown): SourceRecord[] {
  if (!Array.isArray(value)) return [];
  return value.flatMap((v: Partial<SourceRecord> | null): SourceRecord[] => {
    if (!v || typeof v.name !== "string" || typeof v.at !== "number" || (v.role !== "load" && v.role !== "merge")) return [];
    const c: Partial<SourceRecord["counts"]> = v.counts ?? {};
    const n = (x: unknown) => (typeof x === "number" ? x : 0);
    const counts = {
      channels: n(c.channels),
      zones: n(c.zones),
      scan_lists: n(c.scan_lists),
      talkgroups: n(c.talkgroups),
      talkgroup_lists: n(c.talkgroup_lists),
      radio_ids: n(c.radio_ids),
    };
    return [{ role: v.role, name: v.name, format: typeof v.format === "string" ? v.format : null, counts, at: v.at }];
  });
}

/** What a snapshot is: the current JSON text and metadata, or null if there is nothing to store. */
export type Snapshot = () => Promise<Omit<SavedCopy, "savedAt"> | null>;

export type AutosaveStatus =
  | { state: "idle" }
  | { state: "pending" }
  | { state: "saved"; at: number }
  | { state: "failed" };

export class Autosave {
  /** True once storage failed (unavailable or full): the page must warn before closing. */
  failed = false;
  status: AutosaveStatus = { state: "idle" };
  onStatus: ((status: AutosaveStatus) => void) | null = null;

  private timer: ReturnType<typeof setTimeout> | undefined;
  private db: Promise<IDBDatabase | null> | null = null;
  private seq = 0;

  constructor(private readonly snapshot: Snapshot) {}

  private open(): Promise<IDBDatabase | null> {
    this.db ??= new Promise((resolve) => {
      try {
        const request = indexedDB.open(DB_NAME, 1);
        request.onupgradeneeded = () => request.result.createObjectStore(STORE);
        request.onsuccess = () => resolve(request.result);
        request.onerror = () => resolve(null);
        request.onblocked = () => resolve(null);
      } catch {
        resolve(null); // IndexedDB missing or blocked
      }
    });
    return this.db;
  }

  /** Runs one request against the store; resolves to undefined if anything goes wrong. */
  private async request<T>(mode: IDBTransactionMode, make: (store: IDBObjectStore) => IDBRequest<T>): Promise<T | undefined> {
    const db = await this.open();
    if (!db) {
      this.failed = true;
      return undefined;
    }
    return new Promise((resolve) => {
      try {
        const tx = db.transaction(STORE, mode);
        const req = make(tx.objectStore(STORE));
        tx.oncomplete = () => resolve(req.result);
        tx.onerror = tx.onabort = () => {
          this.failed = true;
          resolve(undefined);
        };
      } catch {
        this.failed = true;
        resolve(undefined);
      }
    });
  }

  /** The stored copy, if there is a usable one. */
  async load(): Promise<SavedCopy | null> {
    const value = await this.request("readonly", (s) => s.get(KEY));
    const copy = value as Partial<SavedCopy> | undefined;
    if (copy && typeof copy.json === "string" && typeof copy.savedAt === "number") {
      return {
        json: copy.json,
        sourceName: String(copy.sourceName ?? "codeplug"),
        format: typeof copy.format === "string" ? copy.format : null,
        savedAt: copy.savedAt,
        unsaved: copy.unsaved === true,
        sources: readSources(copy.sources),
      };
    }
    return null;
  }

  /** Stores the current working copy soon; calls in quick succession store once. */
  schedule(): void {
    clearTimeout(this.timer);
    this.setStatus({ state: "pending" });
    this.timer = setTimeout(() => void this.save(), DEBOUNCE_MS);
  }

  private async save(): Promise<void> {
    const seq = ++this.seq;
    const snap = await this.snapshot();
    if (seq !== this.seq) return;
    if (!snap) {
      this.setStatus({ state: "idle" }); // nothing to store (no working copy), so nothing is pending
      return;
    }
    const savedAt = Date.now();
    const done = await this.request("readwrite", (s) => s.put({ ...snap, savedAt } satisfies SavedCopy, KEY));
    if (seq !== this.seq) return;
    // `put` resolves with the key; undefined means the write failed.
    if (done === undefined) {
      this.failed = true;
      this.setStatus({ state: "failed" });
    } else {
      this.setStatus({ state: "saved", at: savedAt });
    }
  }

  /** Forgets the stored copy (and any save that is waiting). */
  async clear(): Promise<void> {
    clearTimeout(this.timer);
    this.seq++;
    await this.request("readwrite", (s) => s.delete(KEY));
    this.setStatus({ state: "idle" });
  }

  /** Stops a scheduled save, for example when no working copy is open. */
  cancel(): void {
    clearTimeout(this.timer);
    this.seq++;
    this.setStatus({ state: "idle" });
  }

  private setStatus(status: AutosaveStatus): void {
    this.status = status;
    this.onStatus?.(status);
  }
}
