// TypeScript shapes of the JSON that plungle-wasm returns. They mirror the serde output of
// plungle-core (crates/plungle-core/src/{diagnostics,model,values,drivers,ops}.rs); keep them in
// sync by hand when those change.

// ---- Diagnostics --------------------------------------------------------------------------

export type Severity = "error" | "warning" | "info";

/** A stable diagnostic code such as "P0204"; the letter is the category (see docs/diagnostics.md). */
export type CodeId = `${"F" | "T" | "P" | "S" | "B" | "V" | "C" | "E" | "I" | "Q" | "M"}${number}`;

export type ItemKind =
  | "channel"
  | "zone"
  | "scan_list"
  | "talkgroup"
  | "talkgroup_list"
  | "radio_id"
  | "band";

export interface ItemRef {
  kind: ItemKind;
  id: string;
  name: string;
}

/** Where a problem is: the CPS file/line/column and/or the model item/field. All optional. */
export interface Location {
  file?: string;
  line?: number;
  column?: string;
  item?: ItemRef;
  field?: string;
}

export interface Change {
  before: string;
  after: string;
}

export interface Diagnostic {
  code: CodeId;
  severity: Severity;
  message: string;
  /** Absent when the diagnostic has no location. */
  location?: Location;
  help?: string;
  change?: Change;
}

// ---- Codeplug model -----------------------------------------------------------------------

/** Frequencies are integer Hz. */
export type Hz = number;

export type Tone = { ctcss: number } | { dcs: string };
export type Power = "default" | { milliwatts: number };

interface ChannelBase {
  id: string;
  name: string;
  rx_frequency: Hz;
  tx_frequency: Hz;
  rx_only?: boolean;
  power?: Power;
}

export interface FmChannel extends ChannelBase {
  mode: "fm";
  bandwidth: Hz;
  rx_tone?: Tone;
  tx_tone?: Tone;
}

export interface AmChannel extends ChannelBase {
  mode: "am";
}

export interface DmrChannel extends ChannelBase {
  mode: "dmr";
  timeslot: 1 | 2;
  color_code: number;
  talkgroup?: string;
  talkgroup_list?: string;
  radio_id?: string;
}

export type Channel = FmChannel | AmChannel | DmrChannel;

export interface Zone {
  id: string;
  name: string;
  channels: string[];
}

export interface ScanList {
  id: string;
  name: string;
  channels: string[];
}

export interface Talkgroup {
  id: string;
  name: string;
  number: number;
  call_type?: "group" | "private" | "all_call";
  alert?: boolean;
}

export interface TalkgroupList {
  id: string;
  name: string;
  talkgroups: string[];
}

export interface RadioId {
  id: string;
  name: string;
  number: number;
}

/** The shared format, as `saveJson` returns it. The page never edits it directly; edits go through the worker's session. */
export interface Codeplug {
  plungle_format: number;
  source?: string;
  channels: Channel[];
  zones: Zone[];
  scan_lists: ScanList[];
  talkgroups: Talkgroup[];
  talkgroup_lists: TalkgroupList[];
  radio_ids: RadioId[];
}

export interface Counts {
  channels: number;
  zones: number;
  scan_lists: number;
  talkgroups: number;
  talkgroup_lists: number;
  radio_ids: number;
}

// ---- Formats ------------------------------------------------------------------------------

/** A driver's limits (all optional; null = no limit or unknown). Only a subset is shown. */
export interface Limits {
  modes: ("fm" | "am" | "dmr")[];
  channels: number | null;
  channel_name_len: number | null;
  zones: number | null;
  [key: string]: unknown;
}

/** One format: a driver, or plungle JSON (which has `limits: null`). */
export interface DriverInfo {
  id: string;
  name: string;
  radios: string[];
  cps: string;
  can_parse: boolean;
  can_generate: boolean;
  limits: Limits | null;
  files: string[];
  export_instructions: string;
  import_instructions: string;
}

export const PLUNGLE_JSON = "plungle_json";

export type Detection = "no" | "possible" | "likely" | "certain";

export interface DetectionResult {
  driver: string;
  name: string;
  detection: Detection;
}

// ---- Wasm call results --------------------------------------------------------------------

export interface FileEntry {
  path: string;
  size: number;
}

export interface BandplanSummary {
  name: string;
  description: string | null;
}

export interface ImportValue {
  // The codeplug itself stays in the worker (see `EditorUpdate` and the `saveJson` call).
  /** The format that was read (driver id or "plungle_json"). */
  format: string;
  counts: Counts;
  files: FileEntry[];
  bandplan: BandplanSummary;
}

export interface ImportResponse {
  value: ImportValue | null;
  diagnostics: Diagnostic[];
  detected: DetectionResult[];
}

export interface ExportMeta {
  /** Download file name, or null when nothing was produced. */
  name: string | null;
  is_zip: boolean;
  diagnostics: Diagnostic[];
}

export interface ExportResponse extends ExportMeta {
  bytes: Uint8Array;
}

export interface BandplanCheck {
  ok: boolean;
  name: string | null;
  description: string | null;
  bands: number;
  diagnostics: Diagnostic[];
}

export interface ImportOptions {
  /** Driver id, "plungle_json", or undefined to auto-detect. */
  format?: string;
  /** WHATWG encoding label, or undefined for automatic detection. */
  encoding?: string;
}
