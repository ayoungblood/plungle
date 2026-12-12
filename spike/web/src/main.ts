import { fromDrop, fromInput } from "./collect";
import type { FromWorker, NamedFile, Report, ToWorker } from "./protocol";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const status = $("status");
let last: Extract<FromWorker, { type: "result" }> | null = null;

// Created lazily on first use so the wasm isn't fetched until needed.
let worker: Worker | null = null;
function getWorker(): Worker {
  if (!worker) {
    worker = new Worker(new URL("./worker.ts", import.meta.url), { type: "module" });
    worker.onmessage = (ev: MessageEvent<FromWorker>) => onResult(ev.data);
    worker.onerror = (ev) => {
      status.textContent = `Worker failed: ${ev.message}`;
      worker = null; // start a fresh worker (and a fresh wasm instance) next time
    };
  }
  return worker;
}

function run(files: NamedFile[]) {
  if (files.length === 0) { status.textContent = "No files found."; return; }
  status.textContent = `Processing ${files.length} file(s)...`;
  const msg: ToWorker = { type: "run", files };
  getWorker().postMessage(msg);
}

function onResult(m: FromWorker) {
  if (m.type === "error") {
    status.textContent = `plungle hit an internal error: ${m.message}`;
    worker?.terminate(); worker = null; // a trapped wasm instance is unusable
    return;
  }
  last = m;
  status.textContent = "Done.";
  render(m.report);
}

function row(tbody: HTMLElement, cells: (string | number)[], cls?: string) {
  const tr = document.createElement("tr");
  if (cls) tr.className = cls;
  for (const c of cells) { const td = document.createElement("td"); td.textContent = String(c); tr.append(td); }
  tbody.append(tr);
}

function render(r: Report) {
  $("result").hidden = false;
  const files = $("files").querySelector("tbody")!; files.replaceChildren();
  for (const f of r.files) row(files, [f.name, f.bytes, f.encoding, f.replacement_lines.join(", ")]);
  const diags = $("diags").querySelector("tbody")!; diags.replaceChildren();
  for (const d of r.diagnostics) row(diags, [d.severity, d.file ?? "", d.line ?? "", d.message], d.severity);
  $("counts").textContent =
    `channels=${r.channels}, ODS round trip=${r.ods_roundtrip_channels ?? "n/a"}, zip round trip files=${r.zip_roundtrip_files ?? "n/a"}`;
}

function download(name: string, data: string | Uint8Array, type: string) {
  const url = URL.createObjectURL(new Blob([data as BlobPart], { type }));
  const a = document.createElement("a");
  a.href = url; a.download = name; a.click();
  setTimeout(() => URL.revokeObjectURL(url), 10_000);
}
$("dl-json").onclick = () => last && download("channels.json", last.json, "application/json");
$("dl-ods").onclick = () => last && download("channels.ods", last.ods, "application/vnd.oasis.opendocument.spreadsheet");
$("dl-zip").onclick = () => last && download("codeplug-win1252.zip", last.zip, "application/zip");

for (const id of ["pick-files", "pick-folder", "pick-zip"]) {
  const input = $<HTMLInputElement>(id);
  input.onchange = () => { run(fromInput(input)); input.value = ""; };
}

const drop = $("drop");
drop.ondragover = (e) => { e.preventDefault(); drop.classList.add("over"); };
drop.ondragleave = () => drop.classList.remove("over");
drop.ondrop = (e) => {
  e.preventDefault();
  drop.classList.remove("over");
  if (!e.dataTransfer) return;
  // Must call fromDrop synchronously: it grabs the entries before its first await.
  fromDrop(e.dataTransfer).then(run, (err) => { status.textContent = `Drop failed: ${err}`; });
};
