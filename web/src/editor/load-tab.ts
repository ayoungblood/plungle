// The Load tab: drop or pick files (or plungle JSON), choose the format and encoding, start an
// empty codeplug, restore the autosaved working copy, and see the import diagnostics. Everything
// that opens a codeplug goes through here; loading replaces the working copy after confirmation
// if it has unsaved changes (R-WEB-01). With a codeplug open, the user chooses between replacing
// it and merging the files into it (R-MERGE-03); a merge stages the files in the worker, shows the
// conflicts in a dialog, and merges as one undo step.
//
// `files`, `format`, `encoding`, and `imported` describe the last *replacing* load (the Format and
// Encoding menus re-read those files); a merge keeps its own state in `merging`.
import { DiagnosticsPanel } from "../diagnostics-panel";
import { byId, el, setChildren, setOptions } from "../dom";
import { dragHasFiles, fromDrop, fromInput } from "../files";
import { formatSize, plural, safeFileName, sourceName } from "../format";
import { showInstructions } from "../instructions";
import type { EditorUpdate, MergeOptions } from "../editor-types";
import type { NamedFile, StageResult } from "../protocol";
import { countsSummary, severityCounts } from "../report";
import type { ImportResponse } from "../types";
import type { SavedCopy } from "./autosave";
import type { AppContext } from "./context";
import { askLoadMode, openMergeDialog, summarizeMerge } from "./merge-dialog";
import { SourceList } from "./sources";
import type { SourceInfo } from "./store";
import { setBadge } from "./top-tabs";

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

export class LoadTab {
  private files: NamedFile[] = [];
  /** Chosen source format; "" means detect automatically. */
  private format = "";
  private encoding = "";
  private imported: ImportResponse | null = null;
  /** Incremented per import so a slow, outdated response never overwrites a newer one. */
  private importSeq = 0;
  private offer: SavedCopy | null = null;
  /** The files being merged, with the format and encoding chosen for them ("" = automatic). */
  private merging: { files: NamedFile[]; format: string; encoding: string } | null = null;
  /** A question or merge dialog is open (it is modal, but drops still reach the page). */
  private dialogOpen = false;
  /** Called after a merge with the ids of the items it added. */
  onMerged: ((created: string[]) => void) | null = null;

  private readonly formatSelect = byId<HTMLSelectElement>("format");
  private readonly encodingSelect = byId<HTMLSelectElement>("encoding");
  private readonly details = byId<HTMLDetailsElement>("import-details");
  private readonly panel: DiagnosticsPanel;

  constructor(private readonly ctx: AppContext) {
    this.panel = new DiagnosticsPanel({
      reportTitle: () => `plungle ${ctx.version} import report for "${sourceName(this.files.map((f) => f.name))}"`,
      fileBase: () => safeFileName(sourceName(this.files.map((f) => f.name))),
    });
    byId("import-diagnostics").append(this.panel.element);
    setOptions(this.encodingSelect, ENCODINGS);

    this.wirePicker("pick-files-button", "pick-files");
    this.wirePicker("pick-folder-button", "pick-folder");
    this.wirePicker("pick-zip-button", "pick-zip");
    this.wireDropZone();
    this.formatSelect.addEventListener("change", () => {
      if (!this.confirmReplace()) return this.renderSourceOptions();
      this.format = this.formatSelect.value;
      void this.runImport();
    });
    this.encodingSelect.addEventListener("change", () => {
      if (!this.confirmReplace()) {
        this.encodingSelect.value = this.encoding;
        return;
      }
      this.encoding = this.encodingSelect.value;
      void this.runImport();
    });
    byId("new-empty").addEventListener("click", () => void this.newEmpty());
    byId("restore").addEventListener("click", () => void this.restore());
    byId("restore-discard").addEventListener("click", () => void this.discardSaved());
    const sources = byId("sources");
    sources.append(new SourceList(ctx.store, (id) => ctx.formatInfo(id)?.name ?? id).element);
    ctx.store.subscribe((event) => {
      if (event.type === "open") this.showOffer(null);
      // A new or lost working copy also loses the staged codeplug (the worker drops it).
      if (event.type === "open" || event.type === "close") this.merging = null;
      if (event.type === "open" || event.type === "close") sources.hidden = !ctx.store.isOpen;
    });
  }

  // ---- Confirmation -----------------------------------------------------------------------

  /** True if it is fine to replace the working copy (nothing unsaved, or the user agrees). */
  private confirmReplace(): boolean {
    if (!this.ctx.store.unsaved && !this.offer?.unsaved) return true;
    return window.confirm(
      "You have unsaved changes. Loading replaces them.\n\nPress Cancel, then use Export > Save to keep your work first, or OK to continue.",
    );
  }

  // ---- Restore offer ----------------------------------------------------------------------

  /** Shows (or hides, with null) the offer to restore the autosaved working copy. */
  showOffer(copy: SavedCopy | null): void {
    this.offer = copy;
    byId("restore-offer").hidden = copy === null;
    if (copy) {
      const when = new Date(copy.savedAt).toLocaleString();
      byId("restore-text").textContent = copy.unsaved
        ? `Restore your unsaved work: ${copy.sourceName}, saved ${when}.`
        : `Restore your last working copy: ${copy.sourceName}, saved ${when}.`;
    }
  }

  private async restore(): Promise<void> {
    const copy = this.offer;
    if (!copy || this.ctx.isBusy()) return;
    if (!this.confirmReplace()) return;
    this.ctx.dismissCrash();
    await this.openJson(copy, "Restoring your saved work...");
  }

  /** Opens an autosaved copy; used by Restore and after the worker was lost. */
  async openJson(copy: SavedCopy, message: string): Promise<boolean> {
    const result = await this.ctx.working("openJson", message, () =>
      this.ctx.engine.call("openJson", { text: copy.json, bandplan: this.ctx.bandplan }),
    );
    if (!result) return false;
    if (!result.update) {
      this.showImportProblems(result.diagnostics, "The saved copy could not be opened.");
      return false;
    }
    // A copy saved before sources were kept has just the original load.
    const sources = copy.sources.length > 0 ? copy.sources : [{ role: "load" as const, name: copy.sourceName, format: copy.format, counts: result.update.delta.counts, at: copy.savedAt }];
    await this.open(result.update, { name: copy.sourceName, format: copy.format, origin: "restored", files: [], encodings: new Map(), sources }, copy.unsaved);
    return true;
  }

  private async discardSaved(): Promise<void> {
    await this.ctx.autosave.clear();
    this.showOffer(null);
    this.ctx.setStatus("Discarded the saved working copy.");
  }

  // ---- New empty --------------------------------------------------------------------------

  private async newEmpty(): Promise<void> {
    if (this.ctx.isBusy() || !this.confirmReplace()) return;
    this.ctx.dismissCrash();
    const result = await this.ctx.working("newEmpty", "Creating an empty codeplug...", () =>
      this.ctx.engine.call("newEmpty", { bandplan: this.ctx.bandplan }),
    );
    if (!result?.update) return;
    const sources = [{ role: "load" as const, name: "codeplug", format: null, counts: result.update.delta.counts, at: Date.now() }];
    await this.open(result.update, { name: "codeplug", format: null, origin: "new", files: [], encodings: new Map(), sources });
    this.ctx.setStatus("Started an empty codeplug. Use the tabs below to add to it.");
  }

  /** Hands a new working copy to the store. */
  private async open(update: EditorUpdate, source: SourceInfo, unsaved = false): Promise<void> {
    await this.ctx.guard("fields", () => this.ctx.store.open(update, source, unsaved));
  }

  // ---- Loading files ----------------------------------------------------------------------

  async loadFiles(files: NamedFile[]): Promise<void> {
    if (this.ctx.isBusy()) {
      // Drops are accepted anywhere on the page, even while the controls are locked.
      this.ctx.setStatus("plungle is busy. Wait for it to finish, or cancel, then load the files again.");
      return;
    }
    if (this.dialogOpen) {
      this.ctx.setStatus("Finish or cancel the open dialog, then load the files again.");
      return;
    }
    if (files.length === 0) {
      this.ctx.setStatus("No files found. Choose or drop the files a CPS exported.");
      return;
    }
    if (this.ctx.store.isOpen) {
      // Ask every time: replacing discards work, merging keeps it.
      this.dialogOpen = true;
      const mode = await askLoadMode(files.length === 1 ? `"${files[0]?.name}"` : `these ${plural(files.length, "file")}`);
      this.dialogOpen = false;
      if (mode === null) {
        this.ctx.setStatus("Loading cancelled; your working copy is unchanged.");
        return;
      }
      if (mode === "merge") return this.startMerge(files);
    }
    if (!this.confirmReplace()) {
      this.ctx.setStatus("Loading cancelled; your working copy is unchanged.");
      return;
    }
    this.files = files;
    this.format = "";
    this.encoding = "";
    this.encodingSelect.value = "";
    this.imported = null;
    this.ctx.topTabs.select("load");
    this.render();
    await this.runImport();
  }

  // ---- Merging ----------------------------------------------------------------------------

  private async startMerge(files: NamedFile[]): Promise<void> {
    this.merging = { files, format: "", encoding: "" };
    await this.stageAndAsk();
  }

  /** Reads the files into the worker's staging area (nothing changes yet) and shows the conflicts. */
  private async stageAndAsk(): Promise<void> {
    const merging = this.merging;
    if (!merging) return;
    this.ctx.dismissCrash();
    const result = await this.ctx.working("stageImport", `Reading ${plural(merging.files.length, "file")} to merge...`, () =>
      this.ctx.engine.call("stageImport", {
        files: merging.files,
        options: { format: merging.format || undefined, encoding: merging.encoding || undefined },
        bandplan: this.ctx.bandplan,
      }),
    );
    if (!result) {
      this.merging = null; // failed or cancelled (a lost worker also lost the staged codeplug)
      return;
    }
    const name = sourceName(merging.files.map((f) => f.name));
    const readable = result.value !== null;
    this.ctx.setStatus(readable ? `Read ${name}. Choose how to merge it, or cancel.` : "These files could not be read, so they cannot be merged.");
    this.dialogOpen = true;
    openMergeDialog({
      sourceName: name,
      result,
      format: merging.format,
      encoding: merging.encoding,
      formatOptions: [
        { value: "", label: "Detect automatically" },
        ...this.ctx.formats.filter((f) => f.can_parse).map((f) => ({ value: f.id, label: f.name + (result.detected.some((d) => d.driver === f.id) ? " (detected)" : "") })),
      ],
      encodingOptions: ENCODINGS,
      reportTitle: `plungle ${this.ctx.version} report for merging "${name}"`,
      onRestage: (format, encoding) => {
        this.dialogOpen = false;
        merging.format = format;
        merging.encoding = encoding;
        void this.stageAndAsk();
      },
      onMerge: (options) => {
        this.dialogOpen = false;
        void this.merge(name, result, options);
      },
      onCancel: () => {
        this.dialogOpen = false;
        this.merging = null;
        void this.ctx.guard("discardStaged", () => this.ctx.engine.call("discardStaged", {}));
        this.ctx.setStatus("Merge cancelled; your working copy is unchanged.");
      },
    });
  }

  private async merge(name: string, staged: StageResult, options: MergeOptions): Promise<void> {
    const value = staged.value;
    if (!value) return;
    const applied = await this.ctx.working("mergeStaged", `Merging "${name}"...`, () =>
      this.ctx.store.merge(options, (a) => summarizeMerge(a, name)),
    );
    this.merging = null;
    if (!applied) return;
    if (!applied.ok) {
      this.ctx.setStatus("The merge was not applied; your working copy is unchanged.");
      return;
    }
    this.ctx.store.addSource({ role: "merge", name, format: value.format, counts: value.counts, at: Date.now() });
    this.ctx.topTabs.select(null); // show the editor and its notice
    this.ctx.setStatus(`Merged "${name}": ${plural(applied.created.length, "item")} added. Undo takes the merge back.`);
    this.onMerged?.(applied.created);
  }

  /** Reads the loaded files with the current format/encoding choice; on success they become the working copy. */
  private async runImport(): Promise<void> {
    const seq = ++this.importSeq;
    this.ctx.dismissCrash();
    const response = await this.ctx.working("import", `Reading ${plural(this.files.length, "file")}...`, () =>
      this.ctx.engine.call("import", {
        files: this.files,
        options: { format: this.format || undefined, encoding: this.encoding || undefined },
        bandplan: this.ctx.bandplan,
      }),
    );
    if (seq !== this.importSeq) return; // a newer import replaced this one
    // A failed or cancelled import must not leave results of different files or settings on screen.
    this.imported = response ?? null;
    this.render();
    if (!response) return;

    const value = response.value;
    if (value && response.update) {
      const source: SourceInfo = {
        name: sourceName(this.files.map((f) => f.name)),
        format: value.format,
        origin: "files",
        files: value.files,
        encodings: this.encodingNotes(),
        sources: [{ role: "load", name: sourceName(this.files.map((f) => f.name)), format: value.format, counts: value.counts, at: Date.now() }],
      };
      await this.open(response.update, source);
      this.ctx.setStatus(
        `Read ${plural(value.counts.channels, "channel")} (${countsSummary(response.diagnostics)}). ` +
          (response.diagnostics.length > 0 ? "Details are in the Load tab." : "Edit it below, or export it."),
      );
    } else {
      this.ctx.topTabs.select("load");
      this.ctx.setStatus("These files could not be read. See the problems listed below the files.");
    }
  }

  // ---- Display ----------------------------------------------------------------------------

  /** Detected encodings arrive as T0001 info diagnostics located at the file ("Read as UTF-8 (...)"). */
  private encodingNotes(): Map<string, string> {
    const notes = new Map<string, string>();
    for (const d of this.imported?.diagnostics ?? []) {
      if (d.code === "T0001" && d.location?.file) notes.set(d.location.file, d.message);
    }
    return notes;
  }

  private render(): void {
    this.renderFileList();
    this.renderSourceOptions();
    const response = this.imported;
    if (response) this.showImportProblems(response.diagnostics, null);
    else this.details.hidden = true;
  }

  /** The import diagnostics, collapsed once the codeplug was read without errors. */
  private showImportProblems(diagnostics: ImportResponse["diagnostics"], failure: string | null): void {
    this.panel.set(diagnostics);
    const counts = severityCounts(diagnostics);
    this.details.hidden = diagnostics.length === 0;
    this.details.open = failure !== null || counts.error > 0 || !this.imported?.value;
    byId("import-summary").textContent = failure ?? `Problems found while reading (${countsSummary(diagnostics)})`;
    const notable = counts.error + counts.warning;
    setBadge(byId("load-badge"), notable === 0 ? null : counts.error > 0 ? "sev-error" : "sev-warning", String(notable));
  }

  private renderFileList(): void {
    const value = this.imported?.value;
    const entries = value
      ? value.files.map((f) => ({ path: f.path, size: f.size }))
      : this.files.map((f) => ({ path: f.name, size: f.file.size }));
    const encodingNote = this.encodingNotes();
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
    byId("source-options").hidden = this.files.length === 0;
  }

  populateSourceFormats(): void {
    const detected = this.imported?.detected ?? [];
    setOptions(this.formatSelect, [
      { value: "", label: "Detect automatically" },
      ...this.ctx.formats
        .filter((f) => f.can_parse)
        .map((f) => ({
          value: f.id,
          label: f.name + (detected.some((d) => d.driver === f.id) ? " (detected)" : ""),
        })),
    ]);
  }

  private renderSourceOptions(): void {
    const value = this.imported?.value;
    const detected = this.imported?.detected ?? [];
    this.populateSourceFormats();
    // Show what was actually used when detecting automatically.
    this.formatSelect.value = this.format || value?.format || detected[0]?.driver || "";

    const hint = byId("format-hint");
    const best = detected[0];
    if (this.format) hint.textContent = "";
    else if (best) hint.textContent = `Detected: ${best.name} (${best.detection}). Change it if that is wrong.`;
    else hint.textContent = "Could not recognize these files. Choose the format from the list.";

    const shown = this.ctx.formatInfo(this.formatSelect.value);
    showInstructions(byId("source-instructions"), shown ? `How to export from ${shown.cps}` : "", shown, shown?.export_instructions);
  }

  // ---- Wiring -----------------------------------------------------------------------------

  private wirePicker(buttonId: string, inputId: string): void {
    const input = byId<HTMLInputElement>(inputId);
    byId(buttonId).addEventListener("click", () => input.click());
    input.addEventListener("change", () => {
      const files = fromInput(input);
      input.value = ""; // allow picking the same thing again
      void this.loadFiles(files);
    });
  }

  private wireDropZone(): void {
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
        (files) => this.loadFiles(files),
        (err) => this.ctx.setStatus(`Could not read the dropped items: ${String(err)}`),
      );
    });
  }

  /** Files of the last load attempt, for the bug report. */
  get fileCount(): number {
    return this.files.length;
  }
  get chosenFormat(): string {
    return this.format;
  }
  get chosenEncoding(): string {
    return this.encoding;
  }
}
