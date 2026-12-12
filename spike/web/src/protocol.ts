// Messages between the page and the worker.
export interface Diagnostic { severity: "error" | "warning" | "info"; message: string; file: string | null; line: number | null }
export interface FileInfo { name: string; bytes: number; encoding: string; replacement_lines: number[] }
export interface Report {
  files: FileInfo[]; channels: number;
  ods_roundtrip_channels: number | null; zip_roundtrip_files: number | null;
  diagnostics: Diagnostic[];
}
export interface NamedFile { name: string; file: File }
export type ToWorker = { type: "run"; files: NamedFile[] };
export type FromWorker =
  | { type: "result"; report: Report; json: string; ods: Uint8Array; zip: Uint8Array }
  | { type: "error"; message: string };
