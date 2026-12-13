// TypeScript shapes of the editor JSON (core Session -> wasm -> worker -> page). They mirror the
// serde output of crates/plungle-core/src/edit/; keep them in sync by hand when those change.
import type { Counts, Diagnostic } from "./types";

/** The kinds of item the editor shows (`band` is never edited). */
export type ItemKind =
  | "channel"
  | "zone"
  | "scan_list"
  | "talkgroup"
  | "talkgroup_list"
  | "radio_id";

/** How a field is parsed and which cell editor it gets. `derived` fields are read-only. */
export type FieldType =
  | "text"
  | "frequency"
  | "offset"
  | "tone"
  | "power"
  | "timeout"
  | "squelch"
  | "enum"
  | "bool"
  | "number"
  | "reference"
  | "derived";

export interface FieldOption {
  value: string;
  label: string;
}

/** One column of a kind's table; the grid is built from these. */
export interface FieldInfo {
  key: string;
  label: string;
  type: FieldType;
  editable: boolean;
  help: string;
  /** Only for `enum`. */
  options?: FieldOption[];
  /** Only for `reference`: the kind of item referred to. */
  reference?: ItemKind;
  /** Channel fields only: the modes the field applies to (absent = all). */
  modes?: string[];
  /** Only for `number`. */
  min?: number;
  max?: number;
  /** Suggested column width in characters. */
  width?: number;
}

/** One row as the core formats it. */
export interface ViewRow {
  id: string;
  /** Position in the codeplug (0-based). */
  index: number;
  /** Display text per field key. */
  cells: Record<string, string>;
  /** Editing text per field key (parseable by `set`; references are ids; bools "true"/"false"). */
  values: Record<string, string>;
  /** Field keys that do not apply to this row (e.g. color_code on an FM channel). */
  na: string[];
  /** Zones, scan lists, and talkgroup lists only: member ids in order. */
  members?: string[];
}

/** Changes to one kind since the last delta. */
export interface KindDelta {
  /** New or changed rows. */
  rows: ViewRow[];
  removed: string[];
  /** Present when the id order changed (add, delete, move). */
  order?: string[];
}

/** Only kinds with changes appear. */
export interface ViewDelta {
  kinds: Partial<Record<ItemKind, KindDelta>>;
  counts: Counts;
}

/** A typed edit command; the page never modifies the codeplug itself. */
export type Edit =
  | {
      op: "add";
      kind: ItemKind;
      /** Insert position; omitted = end. */
      at?: number;
      values: Record<string, string>;
      /** Initial members of a zone, scan list, or talkgroup list. */
      members?: string[];
    }
  | { op: "duplicate"; kind: ItemKind; ids: string[]; with_membership: boolean }
  | { op: "delete"; kind: ItemKind; ids: string[] }
  | { op: "set"; kind: ItemKind; ids: string[]; field: string; value: string }
  /** `to` = index the moved block starts at in the resulting list. */
  | { op: "move"; kind: ItemKind; ids: string[]; to: number }
  /** `order` must be a permutation of all ids of the kind. */
  | { op: "reorder"; kind: ItemKind; order: string[] }
  | { op: "set_members"; kind: ItemKind; id: string; members: string[] }
  | { op: "add_members"; kind: ItemKind; id: string; members: string[] }
  /** The edits as one atomic step (one undo); batches cannot be nested. */
  | { op: "batch"; edits: Exclude<Edit, { op: "batch" }>[] };

/** The command's own result: what it created and its side-effect or error diagnostics. */
export interface Applied {
  ok: boolean;
  /** Ids created by add/duplicate (the page selects them). */
  created: string[];
  diagnostics: Diagnostic[];
}

/** Returned by every worker operation that can change the working copy. */
export interface EditorUpdate {
  /** Absent for undo, redo, and open. */
  applied?: Applied;
  delta: ViewDelta;
  /** Full current validation of the working copy. */
  validation: Diagnostic[];
  can_undo: boolean;
  can_redo: boolean;
}
