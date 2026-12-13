// Messages between the page and the wasm worker.
import type {
  Conflict,
  Edit,
  EditorUpdate,
  FieldInfo,
  ItemKind,
  MergeOptions,
  SelectResult,
  Selection,
} from "./editor-types";
import type {
  BandplanCheck,
  Diagnostic,
  DriverInfo,
  ExportResponse,
  ImportOptions,
  ImportResponse,
} from "./types";

/** A file picked or dropped by the user, with the relative path it should have in the package. */
export interface NamedFile {
  name: string;
  file: File;
}

/** An import result plus the new working copy's first view (null when nothing could be read). */
export type ImportResult = ImportResponse & { update: EditorUpdate | null };

/** A staged import (not the working copy): what was read, and how it clashes with the working copy. */
export type StageResult = ImportResponse & { conflicts: Conflict[] };

/** Result of opening a codeplug that was not imported (new, or restored from saved JSON). */
export interface OpenResult {
  diagnostics: Diagnostic[];
  /** Null when it could not be opened (see `diagnostics`); the previous working copy stays. */
  update: EditorUpdate | null;
}

/**
 * Everything the worker can be asked to do, with the result type of each. The working copy lives
 * in the worker (one editing session); `import`, `newEmpty`, and `openJson` replace it when they
 * succeed, and the other session calls fail with an `InputReadError` while there is none. Calls
 * that can change the copy return an `EditorUpdate`: the changed rows, the validation, and undo
 * state.
 */
export interface Calls {
  init: { args: Record<string, never>; result: { version: string; formats: DriverInfo[] } };
  import: {
    args: { files: NamedFile[]; options: ImportOptions; bandplan: string };
    result: ImportResult;
  };
  /** An empty codeplug. `bandplan` is bandplan JSON text, or "" for the built-in one. */
  newEmpty: { args: { bandplan: string }; result: OpenResult };
  /** Opens plungle JSON text (an autosaved or saved copy). */
  openJson: { args: { text: string; bandplan: string }; result: OpenResult };
  /** The columns of every kind of item. */
  fields: { args: Record<string, never>; result: Record<ItemKind, FieldInfo[]> };
  /** `applied` in the result says what the command did, or why it was refused. */
  apply: { args: { edit: Edit }; result: EditorUpdate };
  undo: { args: Record<string, never>; result: EditorUpdate };
  redo: { args: Record<string, never>; result: EditorUpdate };
  /** Ids of a kind ordered by a field's typed value. */
  sortedIds: {
    args: { kind: ItemKind; field: string; descending: boolean };
    result: string[];
  };
  /** Check against a radio format's limits (a driver id), or null for none. `applied.ok` is false if unknown. */
  setCheckTarget: { args: { target: string | null }; result: EditorUpdate };
  /** Bandplan JSON text, or "" for the built-in one. A plan with errors is refused (`applied.ok` false). */
  setBandplan: { args: { bandplan: string }; result: EditorUpdate };
  /** The ids a selection matches (codeplug order); an invalid selection gives no ids and diagnostics. */
  select: { args: { selection: Selection }; result: SelectResult };
  /** Names of the bandplan's bands, for the `band` criterion. */
  bands: { args: Record<string, never>; result: string[] };
  /**
   * Imports files like `import`, but keeps them as the one staged codeplug (replacing any earlier
   * one) instead of replacing the working copy, and lists its conflicts with the working copy.
   * Fails with an `InputReadError` if no codeplug is open. `value` is null if nothing could be read.
   */
  stageImport: {
    args: { files: NamedFile[]; options: ImportOptions; bandplan: string };
    result: StageResult;
  };
  /** Drops the staged codeplug (no-op if none). */
  discardStaged: { args: Record<string, never>; result: null };
  /**
   * Merges the staged codeplug into the working copy as one undo step, then drops it. Fails with
   * an `InputReadError` if nothing is staged. The merge report is `applied.diagnostics`; it can
   * hold very many M0001 (identical) entries.
   */
  mergeStaged: { args: { options: MergeOptions }; result: EditorUpdate };
  /** The working copy as plungle JSON text (for Save and autosave). */
  saveJson: { args: Record<string, never>; result: string };
  /** Converts the working copy; the codeplug never leaves the worker. */
  export: { args: { target: string }; result: ExportResponse };
  checkBandplanText: { args: { text: string }; result: BandplanCheck };
  defaultBandplan: { args: Record<string, never>; result: string };
}

export type Op = keyof Calls;

export type Request = {
  [K in Op]: { id: number; op: K; args: Calls[K]["args"] };
}[Op];

export type Response =
  | { id: number; ok: true; result: unknown }
  // kind "input": a file could not be read (the user's problem); "bug": an unexpected exception
  // (almost always a wasm trap, after which the wasm instance must not be used again).
  | { id: number; ok: false; kind: "input" | "bug"; message: string; console: string[] };
