// What the page's modules share: the engine, the editor store, autosave, and the helpers main.ts
// owns (status line, busy locking, error banner). Keeps the tabs independent of main.ts.
import type { Engine } from "../engine";
import type { Op } from "../protocol";
import type { DriverInfo } from "../types";
import type { Autosave } from "./autosave";
import type { EditorStore } from "./store";
import type { TopTabs } from "./top-tabs";

export interface AppContext {
  readonly engine: Engine;
  readonly store: EditorStore;
  readonly autosave: Autosave;
  readonly topTabs: TopTabs;
  readonly version: string;
  readonly formats: DriverInfo[];
  /** Bandplan override as JSON text; "" means the built-in one. */
  readonly bandplan: string;
  formatInfo(id: string): DriverInfo | undefined;
  setStatus(message: string): void;
  /** Hides the internal-error banner (when the user starts something new). */
  dismissCrash(): void;
  /** Whether a long operation is running (the page is locked). */
  isBusy(): boolean;
  /** Locks the page, shows `message`, and runs `task`; undefined if it failed (already reported). */
  working<T>(op: Op, message: string, task: () => Promise<T>): Promise<T | undefined>;
  /** Runs `task` without locking the page; internal errors reach the banner. undefined if it failed. */
  guard<T>(op: Op, task: () => Promise<T>): Promise<T | undefined>;
}
