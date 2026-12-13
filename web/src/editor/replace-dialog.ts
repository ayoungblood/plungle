// "Find and replace...": plain-text replacement in the names of the selected (or all visible) rows,
// applied by the core as one undo step. The preview here is only for display; the core decides what
// is renamed and refuses names that would become empty.
import { el } from "../dom";
import type { ItemKind } from "../editor-types";
import { plural } from "../format";
import { fieldBlock, openDialog } from "./dialogs";

export interface ReplaceHost {
  kind: ItemKind;
  singular: string;
  /** The rows the replacement can apply to, in codeplug order, with their current names. */
  selected: { id: string; name: string }[];
  visible: { id: string; name: string }[];
  /** Sends the edit; resolves to the core's error message, or null on success. */
  replace(args: { ids: string[]; find: string; replace: string; matchCase: boolean }): Promise<string | null>;
}

/** How many renames the preview lists. */
const PREVIEW_LIMIT = 20;

/**
 * The name after replacing every `find` with `replace`. Display only; the core is authoritative.
 * Without "match case", characters are compared one by one in lower case, like the core's
 * per-character case folding (a regex with the `i` flag folds differently).
 */
function renamed(name: string, find: string, replace: string, matchCase: boolean): string {
  const fold = (c: string) => (matchCase ? c : c.toLowerCase());
  const chars = [...name]; // code points
  const wanted = [...find].map(fold);
  if (wanted.length === 0) return name;
  let out = "";
  for (let i = 0; i < chars.length; ) {
    if (wanted.every((w, k) => chars[i + k] !== undefined && fold(chars[i + k]!) === w)) {
      out += replace;
      i += wanted.length;
    } else {
      out += chars[i];
      i++;
    }
  }
  return out;
}

export function openReplaceDialog(host: ReplaceHost): void {
  const text = (placeholder = "") => el("input", { type: "text", class: "field-control", autocomplete: "off", spellcheck: "false", autocapitalize: "off", placeholder });
  const find = text();
  const replace = text();
  const matchCase = el("input", { type: "checkbox" });
  const scope = el("select", { class: "field-control" });
  const hasSelection = host.selected.length > 0;
  scope.append(
    el("option", { value: "selected" }, `Selected rows (${host.selected.length})`),
    el("option", { value: "visible" }, `All visible rows (${host.visible.length})`),
  );
  (scope.options[0] as HTMLOptionElement).disabled = !hasSelection;
  scope.value = hasSelection ? "selected" : "visible";

  const summary = el("p", { class: "sel-status", role: "status", "aria-live": "polite" });
  const list = el("ul", { class: "replace-preview" });

  const rows = () => (scope.value === "selected" ? host.selected : host.visible);

  const update = () => {
    list.replaceChildren();
    if (find.value === "") {
      summary.textContent = "Enter the text to find.";
      return;
    }
    const changes = rows()
      .map((r) => ({ old: r.name, next: renamed(r.name, find.value, replace.value, matchCase.checked) }))
      .filter((c) => c.old !== c.next);
    const empty = changes.filter((c) => c.next.trim() === "").length;
    summary.textContent =
      changes.length === 0
        ? `No ${host.singular} name contains that text.`
        : `${plural(changes.length, host.singular)} would be renamed${empty > 0 ? `; ${empty} would end up with an empty name, which is refused` : ""}.`;
    for (const c of changes.slice(0, PREVIEW_LIMIT)) {
      list.append(el("li", {}, el("span", {}, c.old), " → ", el("strong", {}, c.next === "" ? "(empty)" : c.next)));
    }
    if (changes.length > PREVIEW_LIMIT) list.append(el("li", { class: "muted" }, `... and ${changes.length - PREVIEW_LIMIT} more`));
  };
  for (const control of [find, replace, matchCase, scope]) control.addEventListener("input", update);
  scope.addEventListener("change", update);

  const body = el(
    "div",
    {},
    fieldBlock("Find", find),
    fieldBlock("Replace with", replace, "Leave empty to delete the found text."),
    el("div", { class: "field" }, el("label", { class: "check" }, matchCase, "Match case")),
    fieldBlock("Apply to", scope),
    summary,
    list,
  );
  update();

  openDialog(
    {
      title: `Find and replace in ${host.singular} names`,
      intro: "Plain text, not patterns. Every occurrence in each name is replaced.",
      body,
      submitLabel: "Replace",
      onSubmit: async () => {
        if (find.value === "") return "Enter the text to find.";
        const ids = rows().map((r) => r.id);
        if (ids.length === 0) return "There are no rows to change.";
        return host.replace({ ids, find: find.value, replace: replace.value, matchCase: matchCase.checked });
      },
    },
    () => find,
  );
}
