// Messages between the page and the wasm worker.
import type {
  BandplanCheck,
  Codeplug,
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

/** Everything the worker can be asked to do, with the result type of each. */
export interface Calls {
  init: { args: Record<string, never>; result: { version: string; formats: DriverInfo[] } };
  import: {
    args: { files: NamedFile[]; options: ImportOptions; bandplan: string };
    result: ImportResponse;
  };
  export: {
    args: { codeplug: Codeplug; target: string };
    result: ExportResponse;
  };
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
