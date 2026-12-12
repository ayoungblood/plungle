// Runs the wasm module off the main thread. Loaded lazily on the first "run".
import init, { Session } from "./pkg/plungle_spike.js";
import type { FromWorker, ToWorker } from "./protocol";

const ready = init(); // fetches + compiles the wasm

self.onmessage = async (ev: MessageEvent<ToWorker>) => {
  const reply = (m: FromWorker, transfer: Transferable[] = []) => self.postMessage(m, { transfer });
  try {
    await ready;
    const session = new Session();
    for (const { name, file } of ev.data.files) {
      session.add_file(name, new Uint8Array(await file.arrayBuffer()));
    }
    const res = session.process();
    const ods = res.ods(), zip = res.zip();
    reply(
      { type: "result", report: JSON.parse(res.report()), json: res.json(), ods, zip },
      [ods.buffer as ArrayBuffer, zip.buffer as ArrayBuffer],
    );
    res.free();
    session.free();
  } catch (e) {
    // A wasm panic surfaces here as a RuntimeError("unreachable"); the module is poisoned afterwards.
    reply({ type: "error", message: e instanceof Error ? `${e.name}: ${e.message}` : String(e) });
  }
};
