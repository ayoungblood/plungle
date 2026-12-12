// Runs the wasm module off the main thread so large codeplugs don't freeze the page.
// The module is loaded lazily on the first request and cached by the browser.
import init, {
  Upload,
  check_bandplan,
  default_bandplan,
  export_codeplug,
  formats,
  version,
} from "./pkg/plungle_wasm.js";
import type { Calls, Op, Request, Response } from "./protocol";
import type { DriverInfo } from "./types";

// A Rust panic is written to console.error by the panic hook just before the wasm instance
// traps. Remember the last few messages so the bug report can include the panic text.
const recentErrors: string[] = [];
const originalConsoleError = console.error.bind(console);
console.error = (...args: unknown[]) => {
  recentErrors.push(args.map(String).join(" ").slice(0, 2000));
  if (recentErrors.length > 5) recentErrors.shift();
  originalConsoleError(...args);
};

let ready: Promise<unknown> | null = null;
function loadWasm(): Promise<unknown> {
  ready ??= init(); // fetches and compiles the wasm once
  return ready;
}

/** Thrown for problems reading the user's files (not bugs in plungle). */
class InputError extends Error {}

type Handlers = { [K in Op]: (args: Calls[K]["args"]) => Promise<Calls[K]["result"]> | Calls[K]["result"] };

const handlers: Handlers = {
  init: () => ({ version: version(), formats: JSON.parse(formats()) as DriverInfo[] }),

  async import({ files, options, bandplan }) {
    const upload = new Upload();
    try {
      for (const { name, file } of files) {
        let bytes: Uint8Array;
        try {
          bytes = new Uint8Array(await file.arrayBuffer());
        } catch (e) {
          throw new InputError(`Could not read "${name}": ${e instanceof Error ? e.message : String(e)}`);
        }
        upload.add_file(name, bytes);
      }
      return JSON.parse(upload.import(JSON.stringify(options), bandplan));
    } finally {
      upload.free();
    }
  },

  export({ codeplug, target }) {
    const result = export_codeplug(JSON.stringify(codeplug), target);
    try {
      return { ...JSON.parse(result.meta()), bytes: result.bytes() };
    } finally {
      result.free();
    }
  },

  checkBandplanText: ({ text }) => JSON.parse(check_bandplan(new TextEncoder().encode(text))),

  defaultBandplan: () => default_bandplan(),
};

self.onmessage = async (ev: MessageEvent<Request>) => {
  const { id, op, args } = ev.data;
  const reply = (response: Response, transfer: Transferable[] = []) =>
    self.postMessage(response, { transfer });
  try {
    await loadWasm();
    // TypeScript can't correlate `op` with `args` through a lookup, hence the cast.
    const result = await (handlers[op] as (a: unknown) => unknown)(args);
    const transfer: Transferable[] = [];
    if (op === "export") transfer.push((result as { bytes: Uint8Array }).bytes.buffer as ArrayBuffer);
    reply({ id, ok: true, result }, transfer);
  } catch (e) {
    const message = e instanceof Error ? `${e.name}: ${e.message}` : String(e);
    reply({
      id,
      ok: false,
      kind: e instanceof InputError ? "input" : "bug",
      message: e instanceof InputError ? e.message : message,
      console: [...recentErrors],
    });
  }
};
