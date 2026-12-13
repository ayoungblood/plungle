// Runs the wasm module off the main thread so large codeplugs don't freeze the page.
// The module is loaded lazily on the first request and cached by the browser.
import init, {
  EditorSession,
  SessionResult,
  Upload,
  check_bandplan,
  default_bandplan,
  formats,
  version,
} from "./pkg/plungle_wasm.js";
import type { EditorUpdate } from "./editor-types";
import type { Calls, NamedFile, Op, Request, Response } from "./protocol";
import type { DriverInfo, ExportResponse, ImportOptions } from "./types";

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

/** Thrown for problems reading the user's files or misuse of the protocol (not bugs in plungle). */
class InputError extends Error {}

// The working copy lives here, in wasm memory, as one editing session. It is lost if the wasm
// traps (the engine then restarts this worker and tells the page).
let session: EditorSession | null = null;

function replaceSession(next: EditorSession): void {
  discardStaged(); // its conflicts were computed against the old working copy
  session?.free();
  session = next;
}

// At most one incoming codeplug waits here for `mergeStaged` (an import that was not installed).
let staged: EditorSession | null = null;

function discardStaged(): void {
  staged?.free();
  staged = null;
}

function current(): EditorSession {
  if (!session) throw new InputError("There is no codeplug open. Open or import a codeplug first.");
  return session;
}

/** Takes the session out of an open/import result (freeing the result) and installs it. */
function install(result: SessionResult): EditorUpdate | null {
  try {
    const next = result.take_session();
    if (!next) return null;
    replaceSession(next);
    // The first update carries every row.
    return JSON.parse(next.update()) as EditorUpdate;
  } finally {
    result.free();
  }
}

/** Reads the files into an `Upload` and imports them; the caller owns (and must free) the result. */
async function runImport(files: NamedFile[], options: ImportOptions, bandplan: string): Promise<SessionResult> {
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
    return upload.import(JSON.stringify(options), bandplan);
  } finally {
    upload.free();
  }
}

type Handlers = { [K in Op]: (args: Calls[K]["args"]) => Promise<Calls[K]["result"]> | Calls[K]["result"] };

const handlers: Handlers = {
  init: () => ({ version: version(), formats: JSON.parse(formats()) as DriverInfo[] }),

  async import({ files, options, bandplan }) {
    const result = await runImport(files, options, bandplan);
    try {
      return { ...JSON.parse(result.meta()), update: install(result) };
    } catch (e) {
      result.free();
      throw e;
    }
  },

  async stageImport({ files, options, bandplan }) {
    const open = current();
    const result = await runImport(files, options, bandplan);
    try {
      const response = JSON.parse(result.meta());
      const next = result.take_session();
      discardStaged();
      if (!next) return { ...response, conflicts: [] };
      staged = next;
      return { ...response, conflicts: JSON.parse(open.conflicts(next)) };
    } finally {
      result.free();
    }
  },

  discardStaged() {
    discardStaged();
    return null;
  },

  mergeStaged({ options }) {
    const open = current();
    if (!staged) throw new InputError("There is no staged codeplug to merge. Load files to merge first.");
    const update = JSON.parse(open.merge(staged, JSON.stringify(options)));
    discardStaged();
    return update;
  },

  newEmpty({ bandplan }) {
    const result = EditorSession.new_empty(bandplan);
    const { diagnostics } = JSON.parse(result.meta());
    return { diagnostics, update: install(result) };
  },

  openJson({ text, bandplan }) {
    const result = EditorSession.open_json(text, bandplan);
    const { diagnostics } = JSON.parse(result.meta());
    return { diagnostics, update: install(result) };
  },

  fields: () => JSON.parse(current().fields()),
  apply: ({ edit }) => JSON.parse(current().apply(JSON.stringify(edit))),
  undo: () => JSON.parse(current().undo()),
  redo: () => JSON.parse(current().redo()),
  select: ({ selection }) => JSON.parse(current().select(JSON.stringify(selection))),
  bands: () => JSON.parse(current().bands()),
  sortedIds: ({ kind, field, descending }) => JSON.parse(current().sorted_ids(kind, field, descending)),
  setCheckTarget: ({ target }) => JSON.parse(current().set_check_target(target ?? "")),
  setBandplan: ({ bandplan }) => JSON.parse(current().set_bandplan(bandplan)),

  saveJson() {
    const text = current().save_json();
    if (!text) throw new InputError("The codeplug could not be saved as JSON.");
    return text;
  },

  export({ target }) {
    const result = current().export(target);
    try {
      return { ...JSON.parse(result.meta()), bytes: result.bytes() } as ExportResponse;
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
