// plungle web page: load -> review -> convert. All conversion logic lives in the Rust core
// (running in a worker); this file only moves data between the page and the worker.
import "./style.css";
import { DiagnosticsPanel } from "./diagnostics-panel";
import { byId, el, setChildren, setOptions } from "./dom";
import { downloadBlob, downloadText } from "./download";
import { BugError, CancelledError, Engine, InputReadError } from "./engine";
import { dragHasFiles, fromDrop, fromInput } from "./files";
import { formatSize, plural, safeFileName, sourceName } from "./format";
import { renderMarkdown } from "./markdown";
import type { NamedFile, Op } from "./protocol";
import { countsSummary, severityCounts } from "./report";
import { renderFiles, renderReview } from "./review";
import {
  type DriverInfo,
  type ExportResponse,
  type ImportResponse,
  PLUNGLE_JSON,
} from "./types";

// Text encodings offered for override ("" = automatic detection). Labels are WHATWG names
// understood by the core.
const ENCODINGS: { value: string; label: string }[] = [
  { value: "", label: "Automatic" },
  { value: "utf-8", label: "UTF-8" },
  { value: "windows-1252", label: "Windows-1252 (Western European)" },
  { value: "utf-16le", label: "UTF-16 little-endian" },
  { value: "utf-16be", label: "UTF-16 big-endian" },
  { value: "iso-8859-1", label: "ISO-8859-1 (Latin-1)" },
  { value: "windows-1250", label: "Windows-1250 (Central European)" },
  { value: "windows-1251", label: "Windows-1251 (Cyrillic)" },
  { value: "gbk", label: "GBK (Simplified Chinese)" },
  { value: "shift_jis", label: "Shift JIS (Japanese)" },
];

const BANDPLAN_KEY = "plungle.bandplan";
const ISSUES_URL = "https://github.com/ayoungblood/plungle/issues/new";

// ---- State ----------------------------------------------------------------------------------

const engine = new Engine();

const state = {
  version: "",
  formats: [] as DriverInfo[],
  files: [] as NamedFile[],
  /** Chosen source format; "" means detect automatically. */
  format: "",
  encoding: "",
  /** Bandplan override (JSON text); "" means the built-in default. */
  bandplan: "",
  imported: null as ImportResponse | null,
  /** A finished conversion, with the target and source name it was made for. */
  exported: null as { response: ExportResponse; target: string; source: string } | null,
  /** Incremented whenever a conversion result is discarded or replaced (see runExport). */
  exportSeq: 0,
  /** Incremented per import so a slow, outdated response never overwrites a newer one. */
  importSeq: 0,
  /** Number of operations running; the page is locked while it is above zero. */
  busy: 0,
};

// ---- Elements -------------------------------------------------------------------------------

const statusEl = byId("status");
const crashEl = byId("crash");
const formatSelect = byId<HTMLSelectElement>("format");
const encodingSelect = byId<HTMLSelectElement>("encoding");
const targetSelect = byId<HTMLSelectElement>("target");
const convertButton = byId<HTMLButtonElement>("convert");
const controls = byId<HTMLFieldSetElement>("controls");
const cancelButton = byId<HTMLButtonElement>("cancel");
const downloadButton = byId<HTMLButtonElement>("download");
const confirmRow = byId("confirm-row");
const confirmBox = byId<HTMLInputElement>("confirm");

const importPanel = new DiagnosticsPanel({
  reportTitle: () => `plungle ${state.version} import report for "${sourceName(state.files.map((f) => f.name))}"`,
  fileBase: () => safeFileName(sourceName(state.files.map((f) => f.name))),
});
byId("review-diagnostics").append(importPanel.element);

const exportPanel = new DiagnosticsPanel({
  reportTitle: () =>
    `plungle ${state.version} conversion report for "${state.exported?.source ?? ""}" to ${state.exported?.target ?? ""}`,
  fileBase: () => `${safeFileName(state.exported?.source ?? "codeplug")}-${state.exported?.target ?? "report"}`,
});
byId("result-diagnostics").append(exportPanel.element);

const bandplanPanel = new DiagnosticsPanel({
  reportTitle: () => `plungle ${state.version} bandplan check`,
  fileBase: () => "bandplan",
});
byId("bandplan-result").append(bandplanPanel.element);
bandplanPanel.element.hidden = true;

// ---- Small UI helpers -----------------------------------------------------------------------

function setStatus(message: string): void {
  statusEl.textContent = message;
}

/** How long an operation runs before a Cancel button appears. */
const CANCEL_AFTER_MS = 3000;
let elapsedTimer: ReturnType<typeof setInterval> | undefined;

/** Locks the page while any operation runs; after a few seconds offers Cancel with the elapsed time. */
function startBusy(): void {
  if (state.busy++ > 0) return;
  controls.disabled = true;
  statusEl.setAttribute("aria-busy", "true");
  const started = Date.now();
  elapsedTimer = setInterval(() => {
    const seconds = Math.round((Date.now() - started) / 1000);
    if (seconds * 1000 >= CANCEL_AFTER_MS) {
      cancelButton.hidden = false;
      cancelButton.textContent = `Cancel (${seconds} s)`;
    }
  }, 1000);
}

function endBusy(): void {
  if (--state.busy > 0) return;
  clearInterval(elapsedTimer);
  cancelButton.hidden = true;
  controls.disabled = false;
  statusEl.removeAttribute("aria-busy");
}

/** Runs `task` (an engine call for `op`) while showing `message`; shows internal errors and unreadable files. */
async function working<T>(op: Op, message: string, task: () => Promise<T>): Promise<T | undefined> {
  startBusy();
  setStatus(message);
  try {
    const result = await task();
    crashEl.hidden = true;
    return result;
  } catch (e) {
    if (e instanceof CancelledError) {
      setStatus("Cancelled. plungle was restarted; you can try again.");
    } else if (e instanceof InputReadError) {
      setStatus(e.message);
    } else {
      showCrash(e instanceof BugError ? e : new BugError(String(e), op, []));
      setStatus("plungle hit an internal error (see the message above).");
    }
    return undefined;
  } finally {
    endBusy();
  }
}

/** The "this is a plungle bug" banner with a copyable bug report (R-ROB-04). */
function showCrash(error: BugError): void {
  const report = [
    "plungle bug report",
    `plungle version: ${state.version || "unknown"}`,
    `Browser: ${navigator.userAgent}`,
    `Operation: ${error.op}`,
    `Source format: ${state.format || "auto"}   Encoding: ${state.encoding || "auto"}   Target: ${targetSelect.value || "none"}`,
    `Files: ${plural(state.files.length, "file")} (names and contents not included)`,
    `Error: ${error.message}`,
    ...(error.consoleOutput.length ? ["Console:", ...error.consoleOutput] : []),
  ].join("\n");

  const textarea = el("textarea", { readonly: "", rows: "8", "aria-label": "Bug report", class: "bug-report" });
  textarea.value = report;
  const copy = el("button", { type: "button" }, "Copy bug report");
  copy.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(report);
      setStatus("Bug report copied.");
    } catch {
      textarea.select(); // clipboard blocked: let the user copy by hand
      setStatus("Select the text and copy it.");
    }
  });
  setChildren(
    crashEl,
    el("h2", {}, "plungle hit an internal error"),
    el(
      "p",
      {},
      "This is a bug in plungle, not a problem with your files. plungle has been restarted, so you can try again. " +
        "Please report it with the text below. The report leaves out your codeplug and file names, but the error " +
        "text can quote a fragment of a file (for example a name or value that triggered the bug), so read it " +
        "and remove anything you do not want to share.",
    ),
    textarea,
    el(
      "p",
      { class: "button-row" },
      copy,
      el("a", { class: "button", href: ISSUES_URL, target: "_blank", rel: "noopener noreferrer" }, "Open a GitHub issue"),
    ),
  );
  crashEl.hidden = false;
  crashEl.scrollIntoView({ block: "nearest" });
}

function formatInfo(id: string): DriverInfo | undefined {
  return state.formats.find((f) => f.id === id);
}

function showInstructions(container: HTMLElement, heading: string, info: DriverInfo | undefined, text: string | undefined): void {
  if (!info || !text) {
    container.hidden = true;
    return;
  }
  setChildren(container, el("h3", {}, heading), renderMarkdown(text));
  container.hidden = false;
}

// ---- Step 1: load ---------------------------------------------------------------------------

/** Detected encodings arrive as T0001 info diagnostics located at the file ("Read as UTF-8 (...)"). */
function encodingNotes(): Map<string, string> {
  const notes = new Map<string, string>();
  for (const d of state.imported?.diagnostics ?? []) {
    if (d.code === "T0001" && d.location?.file) notes.set(d.location.file, d.message);
  }
  return notes;
}

function renderFileList(): void {
  const value = state.imported?.value;
  const entries = value
    ? value.files.map((f) => ({ path: f.path, size: f.size }))
    : state.files.map((f) => ({ path: f.name, size: f.file.size }));
  const encodingNote = encodingNotes();
  const MAX = 50;
  const items = entries.slice(0, MAX).map((f) =>
    el(
      "li",
      {},
      el("span", { class: "file-name" }, f.path),
      ` (${formatSize(f.size)})`,
      encodingNote.has(f.path) && el("span", { class: "muted" }, ` - ${encodingNote.get(f.path)}`),
    ),
  );
  if (entries.length > MAX) items.push(el("li", { class: "muted" }, `...and ${entries.length - MAX} more`));
  setChildren(byId("file-list"), ...items);
  byId("loaded").hidden = entries.length === 0;
  byId("source-options").hidden = state.files.length === 0;
}

function populateSourceFormats(): void {
  const detected = state.imported?.detected ?? [];
  setOptions(formatSelect, [
    { value: "", label: "Detect automatically" },
    ...state.formats
      .filter((f) => f.can_parse)
      .map((f) => ({
        value: f.id,
        label: f.name + (detected.some((d) => d.driver === f.id) ? " (detected)" : ""),
      })),
  ]);
}

function renderSourceOptions(): void {
  const value = state.imported?.value;
  const detected = state.imported?.detected ?? [];
  populateSourceFormats();
  // Show what was actually used when detecting automatically.
  formatSelect.value = state.format || value?.format || detected[0]?.driver || "";

  const hint = byId("format-hint");
  const best = detected[0];
  if (state.format) hint.textContent = "";
  else if (best) hint.textContent = `Detected: ${best.name} (${best.detection}). Change it if that is wrong.`;
  else hint.textContent = "Could not recognize these files. Choose the format from the list.";

  const shown = formatInfo(formatSelect.value);
  showInstructions(
    byId("source-instructions"),
    shown ? `How to export from ${shown.cps}` : "",
    shown,
    shown?.export_instructions,
  );
}

async function loadFiles(files: NamedFile[]): Promise<void> {
  if (state.busy > 0) {
    // Drops are accepted anywhere on the page, even while the controls are locked.
    setStatus("plungle is busy. Wait for it to finish, or cancel, then load the files again.");
    return;
  }
  if (files.length === 0) {
    setStatus("No files found. Choose or drop the files a CPS exported.");
    return;
  }
  state.files = files;
  state.format = "";
  state.encoding = "";
  encodingSelect.value = "";
  state.imported = null;
  resetExport();
  renderAll();
  await runImport();
}

/** Redraws everything that depends on the loaded files and the import result. */
function renderAll(): void {
  renderFileList();
  renderSourceOptions();
  renderReviewSection();
  renderConvertSection();
}

/** Reads the loaded files with the current format/encoding choice and shows the result. */
async function runImport(): Promise<void> {
  const seq = ++state.importSeq;
  const response = await working("import", `Reading ${plural(state.files.length, "file")}...`, () =>
    engine.call("import", {
      files: state.files,
      options: { format: state.format || undefined, encoding: state.encoding || undefined },
      bandplan: state.bandplan,
    }),
  );
  if (seq !== state.importSeq) return; // a newer import replaced this one
  // A failed or cancelled import must not leave results of different files or settings on screen.
  state.imported = response ?? null;
  resetExport();
  renderAll();
  if (!response) return;

  const value = response.value;
  if (value) {
    setStatus(`Read ${plural(value.counts.channels, "channel")} (${countsSummary(response.diagnostics)}).`);
  } else {
    setStatus("These files could not be read. See the problems listed under Review.");
  }
}

// ---- Step 2: review -------------------------------------------------------------------------

const COUNT_LABELS: [keyof NonNullable<ImportResponse["value"]>["counts"], string, string][] = [
  ["channels", "channel", "channels"],
  ["zones", "zone", "zones"],
  ["talkgroups", "talkgroup", "talkgroups"],
  ["talkgroup_lists", "talkgroup list", "talkgroup lists"],
  ["scan_lists", "scan list", "scan lists"],
  ["radio_ids", "radio ID", "radio IDs"],
];

function renderReviewSection(): void {
  const response = state.imported;
  byId("review-section").hidden = !response;
  if (!response) return;
  const value = response.value;
  const summary = byId("review-summary");
  if (value) {
    const format = formatInfo(value.format);
    setChildren(
      summary,
      `Read from ${format?.name ?? value.format}. Checked against the bandplan "${value.bandplan.name}". `,
      "Everything below is read-only.",
    );
    setChildren(
      byId("counts"),
      ...COUNT_LABELS.map(([key, one, many]) =>
        el("li", {}, el("strong", {}, String(value.counts[key])), ` ${value.counts[key] === 1 ? one : many}`),
      ),
    );
    renderReview(byId("review-tables"), value.codeplug);
    renderFiles(byId("review-files"), value.files, encodingNotes());
    byId("bandplan-name").textContent = value.bandplan.name;
  } else {
    setChildren(summary, "Nothing could be read from these files.");
    setChildren(byId("counts"));
    setChildren(byId("review-tables"));
    setChildren(byId("review-files"));
  }
  importPanel.set(response.diagnostics);
}

// ---- Step 3: convert ------------------------------------------------------------------------

/** Discards the conversion result; a response still in flight for it is ignored (exportSeq). */
function resetExport(): void {
  state.exportSeq++;
  state.exported = null;
  byId("result").hidden = true;
}

function renderConvertSection(): void {
  const value = state.imported?.value;
  byId("convert-section").hidden = !value;
  if (!value) return;
  const targets = state.formats.filter((f) => f.can_generate);
  const previous = targetSelect.value;
  setOptions(
    targetSelect,
    targets.map((f) => ({ value: f.id, label: f.name })),
  );
  // Default to a different format than the source, since converting to the same one is rarely
  // the goal; keep the user's earlier choice when there is one.
  if (!targets.some((t) => t.id === previous)) {
    targetSelect.value = targets.find((t) => t.id !== value.format)?.id ?? PLUNGLE_JSON;
  }
  renderTargetInstructions();
}

function renderTargetInstructions(): void {
  const info = formatInfo(targetSelect.value);
  showInstructions(byId("target-instructions"), info ? `How to import into ${info.cps}` : "", info, info?.import_instructions);
}

async function runExport(): Promise<void> {
  const value = state.imported?.value;
  if (!value) return;
  resetExport();
  const seq = state.exportSeq;
  // Capture what this conversion is for; the page is locked while it runs, but the result must
  // never be labelled with whatever the selects say later.
  const target = targetSelect.value;
  const source = sourceName(state.files.map((f) => f.name));
  const response = await working("export", "Converting...", () =>
    engine.call("export", { codeplug: value.codeplug, target }),
  );
  if (!response || seq !== state.exportSeq) return;
  state.exported = { response, target, source };
  exportPanel.set(response.diagnostics);
  byId("result").hidden = false;

  const errors = severityCounts(response.diagnostics).error;
  const summary = byId("result-summary");
  const downloadArea = byId("download-area");
  if (response.name === null) {
    summary.textContent = "Nothing was generated. See the errors above.";
    downloadArea.hidden = false;
    downloadButton.hidden = true;
    confirmRow.hidden = true;
    setStatus("Conversion failed.");
    return;
  }
  downloadButton.hidden = false;
  downloadButton.textContent = response.is_zip ? "Download zip" : "Download file";
  summary.textContent =
    `Ready: ${downloadName(state.exported)} (${formatSize(response.bytes.length)}). ` +
    (errors > 0
      ? `The report above lists ${plural(errors, "error")}. Review them before using this file.`
      : response.diagnostics.length === 0
        ? "No problems found."
        : `${countsSummary(response.diagnostics)}.`);
  confirmRow.hidden = errors === 0;
  confirmBox.checked = false;
  downloadButton.disabled = errors > 0;
  setStatus(errors > 0 ? `Converted with ${plural(errors, "error")}.` : "Converted. Check the report, then download.");
  byId("result").scrollIntoView({ block: "nearest" });
}

function downloadName(exported: NonNullable<typeof state.exported>): string {
  const { response, target, source } = exported;
  if (response.is_zip) return `${safeFileName(source)}-${target}.zip`;
  return safeFileName(response.name ?? "codeplug");
}

function mimeFor(name: string): string {
  if (name.endsWith(".zip")) return "application/zip";
  if (name.endsWith(".json")) return "application/json";
  if (name.endsWith(".csv")) return "text/csv";
  return "application/octet-stream";
}

function download(): void {
  const exported = state.exported;
  if (!exported || exported.response.name === null) return;
  const hasErrors = severityCounts(exported.response.diagnostics).error > 0;
  if (hasErrors && !confirmBox.checked) return; // the button is disabled; this is a second guard
  const name = downloadName(exported);
  downloadBlob(name, exported.response.bytes as Uint8Array<ArrayBuffer>, mimeFor(name));
  setStatus(`Downloaded ${name}. Verify the codeplug in your CPS before writing it to a radio.`);
}

// ---- Settings: bandplan ---------------------------------------------------------------------

function storeBandplan(text: string): void {
  try {
    if (text) localStorage.setItem(BANDPLAN_KEY, text);
    else localStorage.removeItem(BANDPLAN_KEY);
  } catch {
    // Storage can be unavailable (private window, blocked); the override then lasts only for the session.
  }
}

function readStoredBandplan(): string {
  try {
    return localStorage.getItem(BANDPLAN_KEY) ?? "";
  } catch {
    return "";
  }
}

function showBandplanName(name: string | null, description: string | null): void {
  byId("bandplan-name").textContent = name ?? "built-in default";
  byId("bandplan-description").textContent = description ?? "";
}

async function useBandplan(text: string): Promise<void> {
  state.bandplan = text;
  storeBandplan(text);
  if (!text) {
    bandplanPanel.element.hidden = true;
    showBandplanName(null, null);
  }
  // Validation results depend on the bandplan, so read the loaded files again.
  if (state.files.length > 0) await runImport();
}

async function uploadBandplan(file: File): Promise<void> {
  const text = await file.text();
  const check = await working("checkBandplanText", "Checking the bandplan...", () => engine.call("checkBandplanText", { text }));
  if (!check) return;
  bandplanPanel.element.hidden = false;
  bandplanPanel.set(check.diagnostics);
  if (!check.ok) {
    setStatus("That bandplan has errors and was not used; the previous bandplan is still active.");
    return;
  }
  showBandplanName(check.name, check.description);
  setStatus(`Using bandplan "${check.name}" (${plural(check.bands, "band")}).`);
  await useBandplan(text);
}

// ---- Wiring ---------------------------------------------------------------------------------

function wirePicker(buttonId: string, inputId: string): void {
  const button = byId(buttonId);
  const input = byId<HTMLInputElement>(inputId);
  button.addEventListener("click", () => input.click());
  input.addEventListener("change", () => {
    const files = fromInput(input);
    input.value = ""; // allow picking the same thing again
    void loadFiles(files);
  });
}

function wireDropZone(): void {
  const zone = byId("drop");
  // The whole page accepts drops, so a drop that misses the zone doesn't navigate away from it.
  document.addEventListener("dragover", (ev) => {
    if (!dragHasFiles(ev)) return;
    ev.preventDefault();
    zone.classList.add("over");
  });
  document.addEventListener("dragleave", (ev) => {
    if (ev.relatedTarget === null) zone.classList.remove("over");
  });
  document.addEventListener("drop", (ev) => {
    if (!dragHasFiles(ev) || !ev.dataTransfer) return;
    ev.preventDefault();
    zone.classList.remove("over");
    // fromDrop must start synchronously: it grabs the entries before its first await.
    fromDrop(ev.dataTransfer).then(
      (files) => loadFiles(files),
      (err) => setStatus(`Could not read the dropped items: ${String(err)}`),
    );
  });
}

function wire(): void {
  wirePicker("pick-files-button", "pick-files");
  wirePicker("pick-folder-button", "pick-folder");
  wirePicker("pick-zip-button", "pick-zip");
  wireDropZone();

  cancelButton.addEventListener("click", () => engine.cancel());

  byId("clear").addEventListener("click", () => {
    state.files = [];
    state.imported = null;
    state.format = "";
    state.importSeq++;
    resetExport();
    renderFileList();
    byId("review-section").hidden = true;
    byId("convert-section").hidden = true;
    byId("source-options").hidden = true;
    setStatus("Cleared.");
  });

  formatSelect.addEventListener("change", () => {
    state.format = formatSelect.value;
    void runImport();
  });
  encodingSelect.addEventListener("change", () => {
    state.encoding = encodingSelect.value;
    void runImport();
  });

  targetSelect.addEventListener("change", () => {
    resetExport();
    renderTargetInstructions();
  });
  convertButton.addEventListener("click", () => void runExport());
  confirmBox.addEventListener("change", () => {
    downloadButton.disabled = !confirmBox.checked;
  });
  downloadButton.addEventListener("click", download);

  const bandplanInput = byId<HTMLInputElement>("bandplan-upload");
  byId("bandplan-upload-button").addEventListener("click", () => bandplanInput.click());
  bandplanInput.addEventListener("change", () => {
    const file = bandplanInput.files?.[0];
    bandplanInput.value = "";
    if (file) void uploadBandplan(file);
  });
  byId("bandplan-reset").addEventListener("click", () => {
    setStatus("Using the built-in bandplan.");
    void useBandplan("");
  });
  byId("bandplan-download").addEventListener("click", async () => {
    const text = await working("defaultBandplan", "Preparing the default bandplan...", () => engine.call("defaultBandplan", {}));
    if (text === undefined) return;
    downloadText("plungle-default-bandplan.json", text, "application/json");
    setStatus("Downloaded plungle-default-bandplan.json.");
  });

  setOptions(encodingSelect, ENCODINGS);
}

async function boot(): Promise<void> {
  wire();
  const info = await working("init", "Loading plungle...", () => engine.call("init", {}));
  if (!info) return;
  state.version = info.version;
  state.formats = info.formats;
  byId("version").textContent = `v${info.version}`;
  populateSourceFormats();

  // Restore a remembered bandplan override, but only if it is still valid.
  const stored = readStoredBandplan();
  if (stored) {
    const check = await working("checkBandplanText", "Checking the saved bandplan...", () => engine.call("checkBandplanText", { text: stored }));
    if (check?.ok) {
      state.bandplan = stored;
      showBandplanName(check.name, check.description);
    } else {
      storeBandplan("");
    }
  }
  setStatus("Ready. Choose or drop your files to begin.");
}

void boot();
