// The page's mirror of the editing session that lives in the worker: the rows of every kind (in
// codeplug order), the validation, and the undo state. Every change goes to the worker as a typed
// edit; the answer (an EditorUpdate) is applied here in order, and listeners redraw what changed.
// The page never edits a codeplug itself (R-EDIT-02).
import type { Engine } from "../engine";
import type { Applied, Edit, EditorUpdate, FieldInfo, ItemKind, MergeOptions, SelectResult, Selection, ViewRow } from "../editor-types";
import type { Counts, Diagnostic, FileEntry, Severity } from "../types";
import { ALL_KINDS } from "./kinds";

/** One codeplug that went into the working copy: the one it started as, or one merged in later. */
export interface SourceRecord {
  role: "load" | "merge";
  name: string;
  /** Driver id the files were read as; null for a new codeplug. */
  format: string | null;
  /** What the source held (a new codeplug: nothing). */
  counts: Counts;
  /** Milliseconds since the epoch, from the page's clock. */
  at: number;
}

/** What the page knows about where the working copy came from. */
export interface SourceInfo {
  /** Base name for downloads (a file, zip, or folder name; "codeplug" if there is none). */
  name: string;
  /** Driver id the files were read as (also kept for a restored copy); null for a new one. */
  format: string | null;
  /** How the working copy came to be. */
  origin: "files" | "new" | "restored";
  files: FileEntry[];
  /** Detected encodings by file path (the T0001 messages), for display. */
  encodings: Map<string, string>;
  /** The original load, then each merge (kept with the autosave; Undo of a merge does not remove its entry). */
  sources: SourceRecord[];
}

export type StoreEvent =
  /** A different working copy: everything is replaced. */
  | { type: "open" }
  /** The working copy is gone (the worker was lost). */
  | { type: "close" }
  /**
   * Rows of one kind changed. `rows` are new or changed rows with `index` already set from the
   * kind's order (so the grid's # column is right); `order` is present when the id order changed.
   */
  | { type: "rows"; kind: ItemKind; rows: ViewRow[]; removed: string[]; order: string[] | null }
  | { type: "validation" }
  | { type: "history" }
  /** The list of sources changed (a merge). */
  | { type: "sources" }
  /** An edit, undo, or redo changed the codeplug (not a check target or bandplan change). */
  | { type: "modified" }
  /** Saved or exported: nothing unsaved any more. */
  | { type: "saved" }
  /** An edit that succeeded had side effects or notes the user should see (with Undo for that edit). */
  | { type: "applied"; applied: Applied };

/** Problems of one item, from the validation. */
interface ItemProblems {
  worst: Severity;
  fields: Map<string, Severity>;
}

const RANK: Record<Severity, number> = { error: 3, warning: 2, info: 1 };
const worse = (a: Severity | undefined, b: Severity): Severity => (a && RANK[a] >= RANK[b] ? a : b);

/** Returned for a command that was dropped because the working copy was replaced meanwhile. */
const STALE: Applied = { ok: false, created: [], diagnostics: [] };

export type SeverityCounts = Record<Severity, number>;
const noCounts = (): SeverityCounts => ({ error: 0, warning: 0, info: 0 });

export class EditorStore {
  isOpen = false;
  source: SourceInfo = { name: "codeplug", format: null, origin: "new", files: [], encodings: new Map(), sources: [] };
  /** Changed since the last Save or Export download. */
  unsaved = false;
  canUndo = false;
  canRedo = false;
  counts: Counts | null = null;
  validation: Diagnostic[] = [];
  /** The driver whose limits are checked (null = none); chosen in the toolbar. */
  checkTarget: string | null = null;
  fields = {} as Record<ItemKind, FieldInfo[]>;

  private readonly rowMaps = {} as Record<ItemKind, Map<string, ViewRow>>;
  private readonly orders = {} as Record<ItemKind, string[]>;
  private problems = {} as Record<ItemKind, Map<string, ItemProblems>>;
  private kindCounts = {} as Record<ItemKind, SeverityCounts>;
  private totalCounts = noCounts();
  private readonly listeners = new Set<(event: StoreEvent) => void>();
  /** Commands run one at a time, so each update is applied before the next command is sent. */
  private tail: Promise<unknown> = Promise.resolve();
  /** Incremented when the working copy is replaced; commands issued for an older one are dropped. */
  private epoch = 0;
  /**
   * True while the page is busy (a load or another long operation): edits, undo, and redo are
   * refused, so none can reach a session that is being replaced. Set by main.ts.
   */
  locked = false;

  constructor(private readonly engine: Engine) {
    this.clear();
  }

  subscribe(listener: (event: StoreEvent) => void): void {
    this.listeners.add(listener);
  }

  private emit(event: StoreEvent): void {
    for (const listener of this.listeners) listener(event);
  }

  // ---- Reading ----------------------------------------------------------------------------

  /** Row ids of a kind in codeplug order. */
  order(kind: ItemKind): string[] {
    return this.orders[kind];
  }

  getRow(kind: ItemKind, id: string): ViewRow | undefined {
    return this.rowMaps[kind].get(id);
  }

  /** All rows of a kind in codeplug order, each with `index` set to its position. */
  getRows(kind: ItemKind): ViewRow[] {
    const map = this.rowMaps[kind];
    return this.orders[kind].flatMap((id) => map.get(id) ?? []);
  }

  /** The worst problem on a cell (`field`) or on the whole item (any of its fields). */
  problemFor(kind: ItemKind, id: string, field?: string): Severity | null {
    const item = this.problems[kind].get(id);
    if (!item) return null;
    return field === undefined ? item.worst : (item.fields.get(field) ?? null);
  }

  /** Counts of the validation diagnostics located at items of this kind. */
  problemCounts(kind: ItemKind): SeverityCounts {
    return this.kindCounts[kind];
  }

  /** Counts of all validation diagnostics (including ones without an item). */
  totalProblems(): SeverityCounts {
    return this.totalCounts;
  }

  // ---- Opening and closing ----------------------------------------------------------------

  /** Replaces the working copy with the one the update describes (the worker already did). */
  async open(update: EditorUpdate, source: SourceInfo, unsaved = false): Promise<void> {
    this.epoch++;
    this.clear();
    if (Object.keys(this.fields).length === 0) this.fields = await this.engine.call("fields", {});
    this.source = source;
    this.isOpen = true;
    this.unsaved = unsaved;
    this.checkTarget = null;
    this.applyUpdate(update);
    this.emit({ type: "open" });
  }

  /** The working copy is gone (the worker crashed or was cancelled). */
  close(): void {
    this.epoch++;
    this.clear();
    this.emit({ type: "close" });
  }

  private clear(): void {
    this.isOpen = false;
    this.unsaved = false;
    this.canUndo = false;
    this.canRedo = false;
    this.counts = null;
    this.validation = [];
    for (const kind of ALL_KINDS) {
      this.rowMaps[kind] = new Map();
      this.orders[kind] = [];
      this.problems[kind] = new Map();
      this.kindCounts[kind] = noCounts();
    }
    this.totalCounts = noCounts();
  }

  markSaved(): void {
    if (!this.unsaved) return;
    this.unsaved = false;
    this.emit({ type: "saved" });
  }

  // ---- Commands ---------------------------------------------------------------------------

  /** Applies an edit. `ok` false means it was refused (see `diagnostics`) and nothing changed. */
  apply(edit: Edit): Promise<Applied> {
    return this.run(() => this.engine.call("apply", { edit }), { changesCodeplug: true, notify: true });
  }

  /**
   * Merges the staged codeplug (in the worker) as one undo step; the caller holds the page lock
   * (a merge is a load), so it runs although the store is locked. `summarize` turns the merge report
   * into the notice that is shown with Undo (the raw report can hold thousands of entries).
   */
  async merge(options: MergeOptions, summarize: (applied: Applied) => Applied): Promise<Applied> {
    const applied = await this.run(() => this.engine.call("mergeStaged", { options }), { changesCodeplug: true, notify: false, whileLocked: true });
    if (applied.ok) this.emit({ type: "applied", applied: summarize(applied) });
    return applied;
  }

  addSource(record: SourceRecord): void {
    this.source.sources.push(record);
    this.emit({ type: "sources" });
  }

  undo(): Promise<Applied> {
    return this.run(() => this.engine.call("undo", {}), { changesCodeplug: true, notify: false });
  }

  redo(): Promise<Applied> {
    return this.run(() => this.engine.call("redo", {}), { changesCodeplug: true, notify: false });
  }

  async setCheckTarget(target: string | null): Promise<Applied> {
    const applied = await this.run(() => this.engine.call("setCheckTarget", { target }), { changesCodeplug: false, notify: false });
    if (applied.ok) this.checkTarget = target;
    return applied;
  }

  setBandplan(bandplan: string): Promise<Applied> {
    return this.run(() => this.engine.call("setBandplan", { bandplan }), { changesCodeplug: false, notify: false });
  }

  /** Ids of a kind sorted by a field's typed value (a view only; the codeplug order is unchanged). */
  sortedIds(kind: ItemKind, field: string, descending: boolean): Promise<string[]> {
    return this.enqueue(() => this.engine.call("sortedIds", { kind, field, descending }));
  }

  /** The ids a selection matches, or its diagnostics. Queued behind pending edits, so it sees them. */
  select(selection: Selection): Promise<SelectResult> {
    return this.enqueue(() => this.engine.call("select", { selection }));
  }

  /** Names of the bandplan's bands. */
  bands(): Promise<string[]> {
    return this.enqueue(() => this.engine.call("bands", {}));
  }

  private enqueue<T>(task: () => Promise<T>): Promise<T> {
    const result = this.tail.then(task, task);
    this.tail = result.catch(() => undefined);
    return result;
  }

  /**
   * Runs one command. `changesCodeplug`: it edits the codeplug (so it is refused while locked and
   * marks the copy unsaved). `notify`: its side effects get a notice with Undo, which is only right
   * for an edit, since Undo takes back the latest edit.
   */
  private run(call: () => Promise<EditorUpdate>, { changesCodeplug, notify, whileLocked = false }: { changesCodeplug: boolean; notify: boolean; whileLocked?: boolean }): Promise<Applied> {
    const epoch = this.epoch;
    return this.enqueue(async () => {
      // Checked when the command's turn comes, so one queued behind a load never reaches the worker.
      if (epoch !== this.epoch || (changesCodeplug && this.locked && !whileLocked)) return STALE;
      const update = await call();
      if (epoch !== this.epoch) return STALE;
      const applied = update.applied ?? { ok: true, created: [], diagnostics: [] };
      this.applyUpdate(update);
      if (changesCodeplug && Object.keys(update.delta.kinds).length > 0) {
        this.unsaved = true;
        this.emit({ type: "modified" });
      }
      if (notify && applied.ok && applied.diagnostics.length > 0) this.emit({ type: "applied", applied });
      return applied;
    });
  }

  // ---- Applying updates -------------------------------------------------------------------

  private applyUpdate(update: EditorUpdate): void {
    this.counts = update.delta.counts;
    // Validation first: the row events below redraw rows with their problem marks.
    this.validation = update.validation;
    this.indexProblems();

    const events: StoreEvent[] = [];
    for (const kind of ALL_KINDS) {
      const delta = update.delta.kinds[kind];
      if (!delta) continue;
      const rows = this.rowMaps[kind];
      for (const id of delta.removed) rows.delete(id);
      const changed = new Map<string, ViewRow>();
      for (const row of delta.rows) {
        rows.set(row.id, row);
        changed.set(row.id, row);
      }
      if (delta.order) {
        this.orders[kind] = delta.order;
      } else {
        // No order change is reported, but be defensive about ids that came or went.
        const gone = new Set(delta.removed);
        const known = new Set(this.orders[kind]);
        this.orders[kind] = [...this.orders[kind].filter((id) => !gone.has(id)), ...delta.rows.map((r) => r.id).filter((id) => !known.has(id))];
      }
      // The core does not diff `index`; the grid shows it in the # column, so keep it right.
      this.orders[kind].forEach((id, i) => {
        const row = rows.get(id);
        if (row && row.index !== i) {
          row.index = i;
          changed.set(id, row);
        }
      });
      events.push({ type: "rows", kind, rows: [...changed.values()], removed: delta.removed, order: delta.order ? this.orders[kind] : null });
    }

    const historyChanged = this.canUndo !== update.can_undo || this.canRedo !== update.can_redo;
    this.canUndo = update.can_undo;
    this.canRedo = update.can_redo;
    for (const event of events) this.emit(event);
    this.emit({ type: "validation" });
    if (historyChanged) this.emit({ type: "history" });
  }

  private indexProblems(): void {
    this.totalCounts = noCounts();
    for (const kind of ALL_KINDS) {
      this.problems[kind] = new Map();
      this.kindCounts[kind] = noCounts();
    }
    for (const d of this.validation) {
      this.totalCounts[d.severity]++;
      const item = d.location?.item;
      if (!item || !(item.kind in this.problems)) continue;
      const kind = item.kind as ItemKind;
      this.kindCounts[kind][d.severity]++;
      let entry = this.problems[kind].get(item.id);
      if (!entry) {
        entry = { worst: d.severity, fields: new Map() };
        this.problems[kind].set(item.id, entry);
      }
      entry.worst = worse(entry.worst, d.severity);
      const field = d.location?.field;
      if (field) entry.fields.set(field, worse(entry.fields.get(field), d.severity));
    }
  }
}
