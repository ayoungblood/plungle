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
  /**
   * Plain-text find and replace in the names of the items (one undo step). Atomic: a name that
   * would become empty refuses the whole edit.
   */
  | { op: "replace_in_names"; kind: ItemKind; ids: string[]; find: string; replace: string; match_case: boolean }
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

// ---- Selection (crates/plungle-core/src/select.rs) ------------------------------------------

/** The test of a `field` criterion; `value` and `value2` are text as typed into the editor. */
export type Op =
  | "is"
  | "is_not"
  | "contains"
  /** Wildcards `*` and `?`, case-insensitive, against the whole displayed text. */
  | "matches"
  | "less"
  | "greater"
  /** `value` <= field <= `value2`. */
  | "between"
  | "empty"
  | "not_empty";

export interface FieldCriterion {
  /** A field key from `fields()`. */
  field: string;
  op: Op;
  /** Absent for `empty` and `not_empty`. */
  value?: string;
  /** Only for `between`. */
  value2?: string;
}

/** One test or a combination; each object has exactly one key naming the test. */
export type Criterion =
  | { all: Criterion[] }
  | { any: Criterion[] }
  | { not: Criterion }
  | { field: FieldCriterion }
  /** 1-based, inclusive. */
  | { position: { from: number; to: number } }
  /** Channels whose RX frequency is in the bandplan band with this name (see `bands`). */
  | { band: string }
  /** A channel in a zone or scan list, or a talkgroup in a talkgroup list; no `id` = in any. */
  | { member_of: { kind: ItemKind; id?: string } };

/** Which items of one kind to select. */
export interface Selection {
  kind: ItemKind;
  match: Criterion;
}

/** Result of `select`; `ids` is empty when `diagnostics` has errors. */
export interface SelectResult {
  /** In codeplug order. */
  ids: string[];
  diagnostics: Diagnostic[];
}

// ---- Merging (crates/plungle-core/src/merge.rs) ----------------------------------------------

export type Resolution =
  | "keep_existing"
  | "keep_both"
  | "replace"
  /** Zones, scan lists, and talkgroup lists only. */
  | "combine";

/** An incoming item with the same kind and name as one already in the working copy. */
export interface Conflict {
  kind: ItemKind;
  /** The id in the incoming codeplug (what `ItemResolution.id` names). */
  incoming_id: string;
  existing_id: string;
  name: string;
  /** Same content apart from id and provenance: merged silently, no resolution needed. */
  identical: boolean;
  existing_summary: string;
  incoming_summary: string;
  /** What else differs, e.g. "TX tone: 100.0 here, 123.0 in the new one"; at most 6, then "and N more". */
  differences: string[];
}

export interface ItemResolution {
  kind: ItemKind;
  /** The incoming id. */
  id: string;
  resolution: Resolution;
}

export interface MergeOptions {
  /** For conflicts without their own entry in `per_item` (default `keep_existing`). */
  default?: Resolution;
  per_item?: ItemResolution[];
}
