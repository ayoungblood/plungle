// The Export tab: Save the working copy as plungle JSON, or export it to a CPS format (the
// former Convert step): pick the target, read its import instructions and the conversion report,
// confirm if the result has errors, then download.
import { DiagnosticsPanel } from "../diagnostics-panel";
import { byId, setOptions } from "../dom";
import { downloadBlob, downloadText } from "../download";
import { formatSize, plural, safeFileName } from "../format";
import { showInstructions } from "../instructions";
import { countsSummary, severityCounts } from "../report";
import { type ExportResponse, PLUNGLE_JSON } from "../types";
import type { AppContext } from "./context";

export class ExportTab {
  /** A finished conversion, with the target and source name it was made for. */
  private exported: { response: ExportResponse; target: string; source: string } | null = null;
  /** Incremented whenever a conversion result is discarded or replaced (see run). */
  private seq = 0;

  private readonly targetSelect = byId<HTMLSelectElement>("target");
  private readonly downloadButton = byId<HTMLButtonElement>("download");
  private readonly confirmRow = byId("confirm-row");
  private readonly confirmBox = byId<HTMLInputElement>("confirm");
  private readonly panel: DiagnosticsPanel;

  constructor(private readonly ctx: AppContext) {
    this.panel = new DiagnosticsPanel({
      reportTitle: () =>
        `plungle ${ctx.version} conversion report for "${this.exported?.source ?? ""}" to ${this.exported?.target ?? ""}`,
      fileBase: () => `${safeFileName(this.exported?.source ?? "codeplug")}-${this.exported?.target ?? "report"}`,
    });
    byId("result-diagnostics").append(this.panel.element);

    byId("save-json").addEventListener("click", () => void this.save());
    byId("export").addEventListener("click", () => void this.run());
    this.targetSelect.addEventListener("change", () => {
      this.reset();
      this.renderInstructions();
    });
    this.confirmBox.addEventListener("change", () => {
      this.downloadButton.disabled = !this.confirmBox.checked;
    });
    this.downloadButton.addEventListener("click", () => this.download());

    ctx.store.subscribe((event) => {
      // A conversion describes the working copy as it was; any change makes it stale.
      if (event.type === "modified" || event.type === "close") this.reset();
      if (event.type === "open") {
        this.reset();
        this.renderTargets();
      }
    });
  }

  /** Discards the conversion result; a response still in flight for it is ignored (seq). */
  private reset(): void {
    this.seq++;
    this.exported = null;
    byId("result").hidden = true;
  }

  private renderTargets(): void {
    const targets = this.ctx.formats.filter((f) => f.can_generate);
    const previous = this.targetSelect.value;
    setOptions(
      this.targetSelect,
      targets.map((f) => ({ value: f.id, label: f.name })),
    );
    // Default to a different format than the source, since exporting to the same one is rarely
    // the goal; keep the user's earlier choice when there is one.
    if (!targets.some((t) => t.id === previous)) {
      const source = this.ctx.store.source.format;
      this.targetSelect.value = targets.find((t) => t.id !== source)?.id ?? PLUNGLE_JSON;
    }
    this.renderInstructions();
  }

  private renderInstructions(): void {
    const info = this.ctx.formatInfo(this.targetSelect.value);
    showInstructions(byId("target-instructions"), info ? `How to import into ${info.cps}` : "", info, info?.import_instructions);
  }

  // ---- Save -------------------------------------------------------------------------------

  private async save(): Promise<void> {
    const name = `${safeFileName(this.ctx.store.source.name)}.json`;
    const text = await this.ctx.working("saveJson", "Saving...", () => this.ctx.engine.call("saveJson", {}));
    if (text === undefined) return;
    downloadText(name, text, "application/json");
    this.ctx.store.markSaved();
    this.ctx.setStatus(`Saved ${name}. Load it again later to continue editing.`);
  }

  // ---- Export -----------------------------------------------------------------------------

  private async run(): Promise<void> {
    if (!this.ctx.store.isOpen) return;
    this.ctx.dismissCrash();
    this.reset();
    const seq = this.seq;
    // Capture what this conversion is for; the page is locked while it runs, but the result must
    // never be labelled with whatever the selects say later.
    const target = this.targetSelect.value;
    const source = this.ctx.store.source.name;
    const response = await this.ctx.working("export", "Converting...", () => this.ctx.engine.call("export", { target }));
    if (!response || seq !== this.seq) return;
    this.exported = { response, target, source };
    this.panel.set(response.diagnostics);
    byId("result").hidden = false;

    const errors = severityCounts(response.diagnostics).error;
    const summary = byId("result-summary");
    if (response.name === null) {
      summary.textContent = "Nothing was generated. See the errors above.";
      this.downloadButton.hidden = true;
      this.confirmRow.hidden = true;
      this.ctx.setStatus("Conversion failed.");
      return;
    }
    this.downloadButton.hidden = false;
    this.downloadButton.textContent = response.is_zip ? "Download zip" : "Download file";
    summary.textContent =
      `Ready: ${this.downloadName(this.exported)} (${formatSize(response.bytes.length)}). ` +
      (errors > 0
        ? `The report above lists ${plural(errors, "error")}. Review them before using this file.`
        : response.diagnostics.length === 0
          ? "No problems found."
          : `${countsSummary(response.diagnostics)}.`);
    this.confirmRow.hidden = errors === 0;
    this.confirmBox.checked = false;
    this.downloadButton.disabled = errors > 0;
    this.ctx.setStatus(errors > 0 ? `Converted with ${plural(errors, "error")}.` : "Converted. Check the report, then download.");
    byId("result").scrollIntoView({ block: "nearest" });
  }

  private downloadName(exported: NonNullable<ExportTab["exported"]>): string {
    const { response, target, source } = exported;
    if (response.is_zip) return `${safeFileName(source)}-${target}.zip`;
    return safeFileName(response.name ?? "codeplug");
  }

  private download(): void {
    const exported = this.exported;
    if (!exported || exported.response.name === null) return;
    const hasErrors = severityCounts(exported.response.diagnostics).error > 0;
    if (hasErrors && !this.confirmBox.checked) return; // the button is disabled; this is a second guard
    const name = this.downloadName(exported);
    downloadBlob(name, exported.response.bytes as Uint8Array<ArrayBuffer>, mimeFor(name));
    this.ctx.store.markSaved();
    this.ctx.setStatus(`Downloaded ${name}. Verify the codeplug in your CPS before writing it to a radio.`);
  }

  get target(): string {
    return this.targetSelect.value;
  }
}

function mimeFor(name: string): string {
  if (name.endsWith(".zip")) return "application/zip";
  if (name.endsWith(".json")) return "application/json";
  if (name.endsWith(".csv")) return "text/csv";
  return "application/octet-stream";
}
