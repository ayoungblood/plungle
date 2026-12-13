// Merging a further codeplug into the working copy (R-MERGE-03): the question "replace or merge?",
// the dialog that lists the conflicts with a resolution per item, and the notice after the merge.
// Both dialogs are modal, so the working copy cannot change while the user decides (the conflicts
// were computed against it). The staged codeplug itself stays in the worker.
import { DiagnosticsPanel } from "../diagnostics-panel";
import { el, setOptions } from "../dom";
import type { Applied, Conflict, ItemKind, MergeOptions, Resolution } from "../editor-types";
import { plural, safeFileName } from "../format";
import type { StageResult } from "../protocol";
import { countsSummary, severityCounts } from "../report";
import type { Diagnostic } from "../types";
import { KIND_LABEL } from "./kinds";

let dialogCount = 0;

/** A modal <dialog> in the page; `finish` closes it, returns the focus, and then runs `after`. */
function modal(dialog: HTMLDialogElement, onEscape: () => void): (after?: () => void) => void {
  const opener = document.activeElement as HTMLElement | null;
  const finish = (after?: () => void) => {
    dialog.close();
    dialog.remove();
    if (opener?.isConnected) opener.focus();
    after?.();
  };
  dialog.addEventListener("cancel", (e) => {
    e.preventDefault(); // Escape: close through our own path so the focus is restored once
    onEscape();
  });
  document.body.append(dialog);
  dialog.showModal();
  return finish;
}

// ---- Replace or merge -------------------------------------------------------------------------

export type LoadMode = "replace" | "merge";

/** Asks what to do with files loaded while a codeplug is open; null if the user cancels. */
export function askLoadMode(what: string): Promise<LoadMode | null> {
  return new Promise((resolve) => {
    const titleId = `dialog-title-${dialogCount++}`;
    const choice = (label: string, text: string, mode: LoadMode) => {
      const button = el("button", { type: "button" }, label);
      button.addEventListener("click", () => finish(() => resolve(mode)));
      return el("div", { class: "choice" }, button, el("p", { class: "muted" }, text));
    };
    const cancel = el("button", { type: "button", class: "secondary" }, "Cancel");
    cancel.addEventListener("click", () => finish(() => resolve(null)));
    const dialog = el(
      "dialog",
      { class: "dialog", "aria-labelledby": titleId },
      el(
        "form",
        { method: "dialog" },
        el("h2", { id: titleId }, "A codeplug is already open"),
        el("p", {}, `What should plungle do with ${what}?`),
        choice(
          "Replace the working copy",
          "Starts over with these files. If you have unsaved changes you are asked before they are discarded.",
          "replace",
        ),
        choice(
          "Merge into the working copy",
          "Adds the channels, zones, and lists of these files to your work. You choose what happens to items that exist in both. One Undo takes the merge back.",
          "merge",
        ),
        el("div", { class: "button-row" }, cancel),
      ),
    );
    const finish = modal(dialog, () => finish(() => resolve(null)));
    cancel.focus(); // the safe choice; nothing happens on a stray Enter
  });
}

// ---- Conflict table ---------------------------------------------------------------------------

export interface MergeDialogOptions {
  sourceName: string;
  result: StageResult;
  /** The format and encoding the files were read with ("" = automatic), and the choices. */
  format: string;
  encoding: string;
  formatOptions: { value: string; label: string }[];
  encodingOptions: { value: string; label: string }[];
  reportTitle: string;
  /** The user chose another format or encoding: read the files again. */
  onRestage(format: string, encoding: string): void;
  onMerge(options: MergeOptions): void;
  /** Cancel or Escape. */
  onCancel(): void;
}

const RESOLUTIONS: { value: Resolution; label: string }[] = [
  { value: "keep_existing", label: "Keep existing" },
  { value: "keep_both", label: "Keep both" },
  { value: "replace", label: "Replace" },
  { value: "combine", label: "Combine members" },
];
const LISTS: ItemKind[] = ["zone", "scan_list", "talkgroup_list"];
const canCombine = (kind: ItemKind) => LISTS.includes(kind);

/** The resolution a row starts with: the default, except that only lists can combine. */
const startingResolution = (all: Resolution, kind: ItemKind): Resolution => (all === "combine" && !canCombine(kind) ? "keep_existing" : all);

/** Rows drawn at first; the rest appear on request so thousands of conflicts stay responsive. */
const PAGE = 100;

/** What differs, if the core says (`Conflict.differences`). */
const differencesOf = (c: Conflict): string[] => (c as { differences?: string[] }).differences ?? [];

export function openMergeDialog(opts: MergeDialogOptions): void {
  const { result } = opts;
  const value = result.value;
  const titleId = `dialog-title-${dialogCount++}`;
  const idPrefix = `merge-${dialogCount++}`;

  const total = value ? Object.values(value.counts).reduce((a, b) => a + b, 0) : 0;
  const identical = result.conflicts.filter((c) => c.identical).length;
  const conflicts = result.conflicts.filter((c) => !c.identical);
  const fresh = Math.max(0, total - result.conflicts.length);

  // Per-row choice, by "kind:incoming id".
  const key = (c: Conflict) => `${c.kind}:${c.incoming_id}`;
  let all: Resolution = "keep_existing";
  const chosen = new Map<string, Resolution>();
  const selects: HTMLSelectElement[] = [];

  const body = el("div", { class: "merge-body" });

  // Format and encoding (open when the files could not be read, so the user can correct them).
  const formatSelect = el("select", { id: `${idPrefix}-format` });
  setOptions(formatSelect, opts.formatOptions);
  formatSelect.value = opts.format || value?.format || result.detected[0]?.driver || "";
  const encodingSelect = el("select", { id: `${idPrefix}-encoding` });
  setOptions(encodingSelect, opts.encodingOptions);
  encodingSelect.value = opts.encoding;
  const restage = () => finish(() => opts.onRestage(formatSelect.value, encodingSelect.value));
  formatSelect.addEventListener("change", restage);
  encodingSelect.addEventListener("change", restage);
  const formatDetails = el(
    "details",
    {},
    el("summary", {}, "Format and text encoding of these files"),
    el(
      "div",
      { class: "field-row" },
      el("div", { class: "field" }, el("label", { for: formatSelect.id }, "Format"), formatSelect),
      el("div", { class: "field" }, el("label", { for: encodingSelect.id }, "Text encoding"), encodingSelect),
    ),
  );
  formatDetails.open = value === null;
  body.append(formatDetails);

  // What was found while reading.
  if (result.diagnostics.length > 0) {
    const panel = new DiagnosticsPanel({ reportTitle: () => opts.reportTitle, fileBase: () => `${safeFileName(opts.sourceName)}-merge` });
    panel.set(result.diagnostics);
    const details = el(
      "details",
      { class: "merge-problems" },
      el("summary", {}, `Problems found while reading (${countsSummary(result.diagnostics)})`),
      panel.element,
    );
    details.open = severityCounts(result.diagnostics).error > 0 || value === null;
    body.append(details);
  }

  const submit = el("button", { type: "submit", class: "primary" }, "Merge");
  const cancel = el("button", { type: "button", class: "secondary" }, value ? "Cancel" : "Close");
  let focus: HTMLElement = cancel;

  if (!value) {
    body.append(el("p", { class: "dialog-error", role: "alert" }, "These files could not be read, so there is nothing to merge. See the problems above, or try another format or encoding."));
    submit.hidden = true;
  } else {
    body.append(
      el(
        "p",
        { class: "merge-summary" },
        el("strong", {}, `${plural(fresh, "new item")}, ${plural(conflicts.length, "conflict")}, ${identical} identical`),
        identical > 0 && ` (${plural(identical, "identical item")} will be merged into the existing ${identical === 1 ? "one" : "ones"} without asking).`,
      ),
    );
    if (conflicts.length > 0) {
      focus = renderConflicts();
    } else {
      body.append(el("p", {}, identical > 0 ? "There is nothing to decide." : "No item has the same kind and name as one in the working copy."));
      focus = submit;
    }
  }

  /** The "for all" choice and the table; returns the control to focus first. */
  function renderConflicts(): HTMLElement {
    const allSelect = el("select", { id: `${idPrefix}-all` });
    setOptions(allSelect, [
      { value: "keep_existing", label: "Keep existing" },
      { value: "keep_both", label: "Keep both (the new one is renamed)" },
      { value: "replace", label: "Replace (the existing item keeps its place, with the new one's settings)" },
      { value: "combine", label: "Combine members (zones and lists; anything else keeps the existing item)" },
    ]);
    allSelect.addEventListener("change", () => {
      all = allSelect.value as Resolution;
      chosen.clear();
      for (const s of selects) s.value = startingResolution(all, s.dataset.kind as ItemKind);
    });

    const showDifferences = conflicts.some((c) => differencesOf(c).length > 0);
    const columns = ["Kind", "Name", "Existing", "Incoming", ...(showDifferences ? ["Differences"] : []), "Resolution"];
    const rows = el("tbody");
    let shown = 0;
    const more = el("button", { type: "button", class: "secondary" });
    const showMore = () => {
      for (const c of conflicts.slice(shown, shown + PAGE)) rows.append(row(c, showDifferences));
      shown = Math.min(conflicts.length, shown + PAGE);
      more.hidden = shown >= conflicts.length;
      more.textContent = `Show ${Math.min(PAGE, conflicts.length - shown)} more (${shown} of ${conflicts.length} shown)`;
    };
    more.addEventListener("click", showMore);
    showMore();

    body.append(
      el("div", { class: "field" }, el("label", { for: allSelect.id }, "Resolution for all conflicts"), allSelect, el("div", { class: "muted field-hint" }, "Choosing here resets every row below; change single rows afterwards.")),
      // A scrollable region must be focusable so keyboard users can scroll it; narrow screens stack the cells instead (see style.css).
      el(
        "div",
        { class: "table-wrap merge-table", role: "region", tabindex: "0", "aria-label": "Conflicts" },
        el(
          "table",
          {},
          el("caption", { class: "visually-hidden" }, "Items that exist in both codeplugs, with a resolution for each"),
          el("thead", {}, el("tr", {}, ...columns.map((h) => el("th", { scope: "col" }, h)))),
          rows,
        ),
      ),
      more,
    );
    return allSelect;
  }

  function row(c: Conflict, showDifferences: boolean): HTMLElement {
    const kind = KIND_LABEL[c.kind].singular;
    const select = el("select", { "aria-label": `Resolution for ${kind} "${c.name}"` });
    setOptions(
      select,
      RESOLUTIONS.filter((r) => r.value !== "combine" || canCombine(c.kind)),
    );
    select.dataset.kind = c.kind;
    select.value = chosen.get(key(c)) ?? startingResolution(all, c.kind);
    select.addEventListener("change", () => chosen.set(key(c), select.value as Resolution));
    selects.push(select);
    // Every cell has its label for the stacked layout at phone width.
    const differences = differencesOf(c);
    const cell = (label: string, ...content: (Node | string)[]) => el("td", { "data-label": label }, ...content);
    return el(
      "tr",
      {},
      cell("Kind", kind),
      cell("Name", c.name),
      cell("Existing", c.existing_summary),
      cell("Incoming", c.incoming_summary),
      showDifferences ? cell("Differences", differences.length > 0 ? differences.join("; ") : "") : null,
      cell("Resolution", select),
    );
  }

  // `selects` holds the rows drawn so far; a row drawn later takes the current default.
  const form = el(
    "form",
    { method: "dialog" },
    el("h2", { id: titleId }, "Merge into the working copy"),
    el("p", { class: "muted" }, `Merging "${opts.sourceName}"${value ? ` (${plural(total, "item")})` : ""}.`),
    body,
    el("div", { class: "button-row" }, submit, cancel),
  );
  const dialog = el("dialog", { class: "dialog merge-dialog", "aria-labelledby": titleId }, form);

  form.addEventListener("submit", (e) => {
    e.preventDefault();
    // Only rows that differ from the default need an entry of their own.
    const per_item = conflicts.flatMap((c) => {
      const resolution = chosen.get(key(c)) ?? startingResolution(all, c.kind);
      return resolution === all ? [] : [{ kind: c.kind, id: c.incoming_id, resolution }];
    });
    finish(() => opts.onMerge({ default: all, per_item }));
  });
  cancel.addEventListener("click", () => finish(opts.onCancel));
  const finish = modal(dialog, () => finish(opts.onCancel));
  focus.focus();
}

// ---- After the merge --------------------------------------------------------------------------

/**
 * The notice shown after a merge, with Undo: the thousands of "identical item" infos collapse into
 * one line (the notice itself groups and orders the rest).
 */
export function summarizeMerge(applied: Applied, sourceName: string): Applied {
  const isIdentical = (d: Diagnostic) => d.code === "M0001";
  const identical = applied.diagnostics.filter(isIdentical).length;
  const rest = applied.diagnostics.filter((d) => !isIdentical(d));
  const head: Diagnostic = {
    code: "M0001",
    severity: "info",
    message: `Merged "${sourceName}": ${plural(applied.created.length, "item")} added${identical > 0 ? `, ${plural(identical, "identical item")} merged into the existing ones` : ""}.`,
  };
  return { ...applied, diagnostics: [head, ...rest] };
}
