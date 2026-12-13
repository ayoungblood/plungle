// The editor toolbar, shown while a codeplug is open: Undo, Redo, the "Check against" target for
// live validation, the autosave status, and an unsaved-changes marker. Also the undo/redo
// keyboard shortcuts and the side-effect notice (which offers Undo).
//
// Hook for the next step: `actions` is an empty container after Redo for the editing buttons
// that are not per-tab.
import { el, setChildren, setOptions } from "../dom";
import type { Applied } from "../editor-types";
import { SEVERITIES } from "../report";
import type { DriverInfo, Diagnostic } from "../types";
import { PLUNGLE_JSON } from "../types";
import type { AutosaveStatus } from "./autosave";
import type { EditorStore } from "./store";

export interface ToolbarHost {
  formats(): DriverInfo[];
  guard<T>(task: () => Promise<T>): Promise<T | undefined>;
  setStatus(message: string): void;
  /** The check target changed (the Problems tab shows what was checked). */
  onCheckTarget(): void;
}

let toolbarCount = 0;

/** Drivers whose limits can be checked: those that can generate output (not plungle JSON). */
export function checkableFormats(formats: DriverInfo[]): DriverInfo[] {
  return formats.filter((f) => f.can_generate && f.id !== PLUNGLE_JSON);
}

export class EditorToolbar {
  readonly element: HTMLElement;
  /** Container for buttons added by later steps. */
  readonly actions = el("span", { class: "toolbar-actions" });

  private readonly undoButton = el("button", { type: "button", class: "secondary" }, "Undo");
  private readonly redoButton = el("button", { type: "button", class: "secondary" }, "Redo");
  private readonly target = el("select", { id: `check-target-${toolbarCount++}` });
  private readonly sourceName = el("span", { class: "toolbar-source" });
  private readonly unsaved = el("span", { class: "toolbar-unsaved" });
  private readonly autosave = el("span", { class: "toolbar-autosave muted" });

  constructor(
    private readonly store: EditorStore,
    private readonly host: ToolbarHost,
  ) {
    this.undoButton.title = "Undo (Ctrl+Z)";
    this.redoButton.title = "Redo (Ctrl+Shift+Z or Ctrl+Y)";
    this.undoButton.addEventListener("click", () => void this.undo());
    this.redoButton.addEventListener("click", () => void this.redo());
    this.target.addEventListener("change", () => void this.changeTarget());

    const label = el("label", { for: this.target.id }, "Check against");
    label.classList.add("toolbar-label");
    this.element = el(
      "div",
      { class: "editor-toolbar", role: "toolbar", "aria-label": "Editor" },
      el("span", { class: "toolbar-group" }, this.undoButton, this.redoButton, this.actions),
      el("span", { class: "toolbar-group toolbar-target" }, label, this.target),
      el("span", { class: "toolbar-group toolbar-info" }, this.sourceName, this.unsaved, this.autosave),
    );

    store.subscribe((event) => {
      if (event.type === "open") this.onOpen();
      if (["open", "close", "history"].includes(event.type)) this.renderHistory();
      if (["open", "close", "modified", "saved"].includes(event.type)) this.renderSaved();
    });
    document.addEventListener("keydown", (e) => this.onKey(e));
    this.renderHistory();
  }

  /** Lists "None" and the drivers; the default is the driver the files were read as, if it can generate. */
  populateTargets(): void {
    const formats = checkableFormats(this.host.formats());
    setOptions(this.target, [{ value: "", label: "None (no radio limits)" }, ...formats.map((f) => ({ value: f.id, label: f.name }))]);
  }

  private onOpen(): void {
    this.populateTargets();
    const format = this.store.source.format;
    const initial = checkableFormats(this.host.formats()).find((f) => f.id === format)?.id ?? "";
    this.target.value = initial;
    if (initial) void this.host.guard(() => this.store.setCheckTarget(initial)).then(() => this.host.onCheckTarget());
  }

  private async changeTarget(): Promise<void> {
    const value = this.target.value || null;
    const applied = await this.host.guard(() => this.store.setCheckTarget(value));
    if (!applied?.ok) {
      this.target.value = this.store.checkTarget ?? "";
      this.host.setStatus("That radio could not be used for checking.");
    }
    this.host.onCheckTarget();
  }

  // ---- Undo and redo ----------------------------------------------------------------------

  async undo(): Promise<void> {
    if (!this.store.canUndo || this.store.locked) return;
    await this.host.guard(() => this.store.undo());
  }

  async redo(): Promise<void> {
    if (!this.store.canRedo || this.store.locked) return;
    await this.host.guard(() => this.store.redo());
  }

  private onKey(e: KeyboardEvent): void {
    if (!this.store.isOpen || this.store.locked || !(e.ctrlKey || e.metaKey) || e.altKey) return;
    // A modal dialog (e.g. the merge question) must not change the document behind it.
    if (document.querySelector("dialog[open]")) return;
    // Text fields and cell editors keep their own undo.
    const t = e.target as HTMLElement | null;
    if (t && (t.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(t.tagName))) return;
    const key = e.key.toLowerCase();
    if (key === "z" && !e.shiftKey) void this.undo();
    else if ((key === "z" && e.shiftKey) || (key === "y" && !e.shiftKey)) void this.redo();
    else return;
    e.preventDefault();
  }

  // ---- Display ----------------------------------------------------------------------------

  private renderHistory(): void {
    this.undoButton.disabled = !this.store.canUndo;
    this.redoButton.disabled = !this.store.canRedo;
  }

  private renderSaved(): void {
    this.sourceName.textContent = this.store.isOpen ? this.store.source.name : "";
    this.unsaved.textContent = this.store.isOpen ? (this.store.unsaved ? "Unsaved changes" : "No unsaved changes") : "";
    this.unsaved.classList.toggle("is-unsaved", this.store.unsaved);
  }

  showAutosave(status: AutosaveStatus, failedStorage: boolean): void {
    let text = "";
    if (failedStorage) text = "Automatic saving is not available in this browser. Save your work to a file.";
    else if (status.state === "pending") text = "Saving...";
    else if (status.state === "saved") text = `Saved in this browser at ${new Date(status.at).toLocaleTimeString()}`;
    this.autosave.textContent = text;
  }
}

/** The dismissible, announced notice after an edit with side effects, with an Undo button. */
export class NoticeBar {
  readonly element = el("div", { class: "edit-notice-area", role: "status", "aria-live": "polite" });

  constructor(private readonly store: EditorStore, private readonly undo: () => Promise<void>) {
    store.subscribe((event) => {
      if (event.type === "applied") this.show(event.applied);
      else if (["modified", "open", "close"].includes(event.type)) this.dismiss();
    });
  }

  dismiss(): void {
    setChildren(this.element);
  }

  private show(applied: Applied): void {
    const worst = SEVERITIES.find((s) => applied.diagnostics.some((d) => d.severity === s)) ?? "info";
    const undo = el("button", { type: "button" }, "Undo");
    undo.addEventListener("click", () => {
      this.dismiss();
      void this.undo();
    });
    const close = el("button", { type: "button", class: "secondary" }, "Dismiss");
    close.addEventListener("click", () => this.dismiss());
    // Rendered after "modified" cleared the area, so this is the notice of the latest edit.
    setChildren(
      this.element,
      el(
        "div",
        { class: `edit-notice sev-${worst}` },
        el("strong", {}, worst === "info" ? "Note about this change" : "This change had side effects"),
        el("ul", {}, ...groupByCode(applied.diagnostics).flatMap(renderGroup)),
        el("div", { class: "button-row" }, undo, close),
      ),
    );
  }
}

/** A code with more entries than this is shown as one line with a "Show all" list. */
const GROUP_LIMIT = 3;

const RANK = Object.fromEntries(SEVERITIES.map((s, i) => [s, i]));

/** The diagnostics grouped by code, worst severity first (otherwise in order of appearance). */
function groupByCode(diagnostics: Diagnostic[]): Diagnostic[][] {
  const groups = new Map<string, Diagnostic[]>();
  for (const d of diagnostics) groups.set(d.code, [...(groups.get(d.code) ?? []), d]);
  return [...groups.values()].sort((a, b) => (RANK[a[0]!.severity] ?? 0) - (RANK[b[0]!.severity] ?? 0));
}

const entry = (d: Diagnostic) =>
  el("li", {}, d.message, d.change && el("span", { class: "muted" }, ` (${d.change.before} → ${d.change.after})`));

function renderGroup(group: Diagnostic[]): HTMLElement[] {
  if (group.length <= GROUP_LIMIT) return group.map(entry);
  const first = group[0]!;
  return [el(
    "li",
    {},
    `${first.message} (and ${group.length - 1} more like this)`,
    el("details", { class: "notice-all" }, el("summary", {}, `Show all ${group.length}`), el("ul", {}, ...group.map(entry))),
  )];
}
