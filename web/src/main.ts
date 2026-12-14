// plungle web page: a Load/Export area above a tabbed codeplug editor. All logic on codeplugs
// lives in the Rust core (running in a worker, which owns the working copy); this file owns what
// the page's modules share (status, busy locking, error banner, settings) and wires them up.
import "./style.css";
import { wireAppearance } from "./appearance";
import { DiagnosticsPanel } from "./diagnostics-panel";
import { byId, el, setChildren } from "./dom";
import { downloadText } from "./download";
import { Autosave } from "./editor/autosave";
import type { AppContext } from "./editor/context";
import { Editor, type EditorHost } from "./editor/editor";
import { ExportTab } from "./editor/export-tab";
import { LoadTab } from "./editor/load-tab";
import { EditorStore } from "./editor/store";
import { EditorToolbar, NoticeBar } from "./editor/toolbar";
import { TopTabs } from "./editor/top-tabs";
import { BugError, CancelledError, Engine, InputReadError } from "./engine";
import { plural } from "./format";
import type { Op } from "./protocol";
import type { DriverInfo } from "./types";

const BANDPLAN_KEY = "plungle.bandplan";
const ISSUES_URL = "https://github.com/ayoungblood/plungle/issues/new";

// ---- State and shared objects ---------------------------------------------------------------

const engine = new Engine();
const store = new EditorStore(engine);

const state = {
  version: "",
  formats: [] as DriverInfo[],
  /** Bandplan override (JSON text); "" means the built-in default. */
  bandplan: "",
  /** Number of operations running; the page is locked while it is above zero. */
  busy: 0,
};

const statusEl = byId("status");
const crashEl = byId("crash");
const controls = byId<HTMLFieldSetElement>("controls");
const settingsControls = byId<HTMLFieldSetElement>("settings-controls");
const cancelButton = byId<HTMLButtonElement>("cancel");
const editorArea = byId("editor-area");

const topTabs = new TopTabs({
  load: { button: byId<HTMLButtonElement>("top-tab-load"), panel: byId("top-panel-load") },
  export: { button: byId<HTMLButtonElement>("top-tab-export"), panel: byId("top-panel-export") },
});
topTabs.setEnabled("export", false);

const autosave = new Autosave(async () => {
  if (!store.isOpen) return null;
  const json = await guard("saveJson", () => engine.call("saveJson", {}));
  if (json === undefined) return null;
  return { json, sourceName: store.source.name, format: store.source.format, unsaved: store.unsaved, sources: [...store.source.sources] };
});

const ctx: AppContext = {
  engine,
  store,
  autosave,
  topTabs,
  get version() {
    return state.version;
  },
  get formats() {
    return state.formats;
  },
  get bandplan() {
    return state.bandplan;
  },
  formatInfo: (id) => state.formats.find((f) => f.id === id),
  setStatus,
  dismissCrash: () => {
    crashEl.hidden = true;
  },
  isBusy: () => state.busy > 0,
  working,
  guard,
};

const loadTab = new LoadTab(ctx);
const exportTab = new ExportTab(ctx);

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
  settingsControls.disabled = true;
  // No edits while a load may replace the working copy: the editor ignores input and the store refuses edits.
  editorArea.inert = true;
  store.locked = true;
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
  settingsControls.disabled = false;
  editorArea.inert = false;
  store.locked = false;
  statusEl.removeAttribute("aria-busy");
}

/** Runs `task` (an engine call for `op`); reports internal errors and unreadable input. undefined if it failed. */
async function guard<T>(op: Op, task: () => Promise<T>): Promise<T | undefined> {
  try {
    return await task();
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
  }
}

/** `guard`, with the page locked and a status message while the task runs. */
async function working<T>(op: Op, message: string, task: () => Promise<T>): Promise<T | undefined> {
  startBusy();
  setStatus(message);
  try {
    return await guard(op, task);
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
    `Source format: ${loadTab.chosenFormat || "auto"}   Encoding: ${loadTab.chosenEncoding || "auto"}   Target: ${exportTab.target || "none"}`,
    `Files: ${plural(loadTab.fileCount, "file")} (names and contents not included)`,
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
      "This is a bug in plungle, not a problem with your files. plungle has been restarted, so you can try again; " +
        "if you were editing, the last automatically saved copy is reopened. " +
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

// ---- The editor -----------------------------------------------------------------------------

const formatName = (id: string) => ctx.formatInfo(id)?.name ?? id;

const toolbar = new EditorToolbar(store, {
  formats: () => state.formats,
  guard: (task) => guard("apply", task),
  setStatus,
  onCheckTarget: () => editor.refreshProblems(),
});

const editorHost: EditorHost = {
  setStatus,
  guard: (task) => guard("apply", task),
  formatName,
  loadJson: () => guard("saveJson", () => engine.call("saveJson", {})),
  problemsTitle: () => `plungle ${state.version} problems in "${store.source.name}"`,
  checkedAgainst: () =>
    store.checkTarget
      ? `the bandplan and the ${formatName(store.checkTarget)} limits`
      : 'the bandplan (choose a radio under "Check against" to check its limits too)',
};
const editor = new Editor(store, editorHost);
const notices = new NoticeBar(store, () => toolbar.undo());
// After a merge, show the new channels (the notice above the editor says what else happened).
loadTab.onMerged = (created) => {
  const channel = created.find((id) => store.getRow("channel", id));
  if (channel) editor.jumpTo("channel", channel);
};

byId("toolbar-slot").append(toolbar.element);
byId("notice-slot").append(notices.element);
byId("editor-slot").append(editor.element);

store.subscribe((event) => {
  switch (event.type) {
    case "open":
      editorArea.hidden = false;
      topTabs.setEnabled("export", true);
      topTabs.select(null); // collapse Load so the editor is in view
      autosave.schedule();
      break;
    case "close":
      editorArea.hidden = true;
      topTabs.setEnabled("export", false);
      autosave.cancel();
      break;
    case "modified":
    case "saved":
    case "sources":
      autosave.schedule();
      break;
  }
});
autosave.onStatus = (status) => toolbar.showAutosave(status, autosave.failed);

// The worker was restarted while it held the working copy (a crash, or the user cancelled a long
// operation): reopen the last automatic save.
engine.onSessionLost = () => void recoverSession();

async function recoverSession(): Promise<void> {
  store.close();
  const copy = await autosave.load();
  if (!copy) {
    topTabs.select("load");
    setStatus("plungle was restarted and your working copy could not be recovered, because no automatic copy had been saved yet. Load your files again.");
    return;
  }
  // Only the last second or so of changes can be missing; treat the copy as unsaved to be safe.
  const ok = await loadTab.openJson({ ...copy, unsaved: true }, "Restoring your working copy...");
  if (ok) {
    setStatus(`plungle was restarted. Your working copy was restored from the automatic copy saved at ${new Date(copy.savedAt).toLocaleTimeString()}; changes made after that are lost.`);
  } else {
    topTabs.select("load");
  }
}

// Warn before closing when the last edit is not safe yet: the automatic copy is still waiting for
// its 1 s delay or being written, or there is no automatic copy at all (no browser storage).
window.addEventListener("beforeunload", (e) => {
  if (store.isOpen && ((autosave.failed && store.unsaved) || autosave.status.state === "pending")) {
    e.preventDefault();
    e.returnValue = "";
  }
});

// ---- Settings: bandplan and saved copy ------------------------------------------------------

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
  // Validation depends on the bandplan: tell the open working copy, which re-validates.
  if (store.isOpen) {
    const applied = await working("setBandplan", "Checking the codeplug against the bandplan...", () => store.setBandplan(text));
    if (applied) setStatus(applied.ok ? "Checked the codeplug against the bandplan again." : "The bandplan could not be applied to the codeplug.");
  }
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

function wire(): void {
  wireAppearance();
  cancelButton.addEventListener("click", () => engine.cancel());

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
  byId("discard-saved").addEventListener("click", async () => {
    await autosave.clear();
    loadTab.showOffer(null);
    setStatus(
      store.isOpen
        ? "Discarded the saved working copy. It is saved again as you keep editing."
        : "Discarded the saved working copy.",
    );
  });
}

async function boot(): Promise<void> {
  wire();
  const info = await working("init", "Loading plungle...", () => engine.call("init", {}));
  if (!info) return;
  state.version = info.version;
  state.formats = info.formats;
  byId("version").textContent = `v${info.version}`;
  loadTab.populateSourceFormats();
  toolbar.populateTargets();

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

  // An automatic copy from an earlier visit is offered for restore.
  const saved = await autosave.load();
  if (saved) loadTab.showOffer(saved);
  toolbar.showAutosave(autosave.status, autosave.failed);
  setStatus(saved ? "Ready. Restore your saved work, or choose or drop your files to begin." : "Ready. Choose or drop your files to begin, or start an empty codeplug.");
}

void boot();
