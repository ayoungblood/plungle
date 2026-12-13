// The quick filter of a tab: a text box that keeps the rows with a matching cell, plus FM/AM/DMR
// chips on Channels, and "only these rows" from Select matching. It only decides which rows are
// shown; the codeplug is never touched.
import { el } from "../dom";
import type { ItemKind, ViewRow } from "../editor-types";

const MODES = [
  { value: "fm", label: "FM" },
  { value: "am", label: "AM" },
  { value: "dmr", label: "DMR" },
];

/** The text of all cells of a row, lower-cased; computed once per row object (rows are replaced when they change). */
const haystacks = new WeakMap<ViewRow, string>();
function haystack(row: ViewRow): string {
  let text = haystacks.get(row);
  if (text === undefined) {
    text = Object.values(row.cells).join("\n").toLowerCase();
    haystacks.set(row, text);
  }
  return text;
}

let filterCount = 0;

export class QuickFilter {
  readonly element: HTMLElement;
  private readonly input = el("input", { type: "search", id: `filter-${filterCount++}`, autocomplete: "off", placeholder: "Filter rows" });
  private readonly summary = el("span", { class: "filter-summary muted", role: "status", "aria-live": "polite" });
  private readonly modes = new Set<string>();
  private readonly chips = new Map<string, HTMLElement>();
  private readonly clearButton = el("button", { type: "button", class: "secondary" }, "Clear filter");
  private text = "";
  /** A fixed set of ids to show (Select matching > Show only these); null = no such restriction. */
  private ids: Set<string> | null = null;
  private timer: ReturnType<typeof setTimeout> | undefined;

  constructor(
    kind: ItemKind,
    label: string,
    private readonly onChange: () => void,
  ) {
    const chips = kind === "channel" ? MODES.map((m) => this.chip(m.value, m.label)) : [];
    this.element = el(
      "div",
      { class: "kind-filter" },
      el("label", { for: this.input.id, class: "visually-hidden" }, `Filter ${label}`),
      this.input,
      chips.length > 0 && el("span", { class: "filter-chips", role: "group", "aria-label": "Show only these modes" }, ...chips),
      this.summary,
      this.clearButton,
    );
    this.clearButton.hidden = true;
    this.clearButton.addEventListener("click", () => this.clear());
    this.input.addEventListener("input", () => {
      // Wait for a pause in typing, so a long list is not re-filtered on every key.
      clearTimeout(this.timer);
      this.timer = setTimeout(() => this.setText(this.input.value), 120);
    });
    this.input.addEventListener("keydown", (e) => {
      if (e.key === "Escape" && this.input.value !== "") {
        e.preventDefault();
        this.input.value = "";
        this.setText("");
      }
    });
  }

  /** Removes every restriction (text, modes, and ids). */
  clear(): void {
    this.reset();
    this.onChange();
  }

  /** Shows only these ids, replacing the text and mode filters. */
  showOnly(ids: string[]): void {
    this.reset();
    this.ids = new Set(ids);
    this.onChange();
  }

  private reset(): void {
    clearTimeout(this.timer);
    this.input.value = "";
    this.text = "";
    this.ids = null;
    this.modes.clear();
    for (const chip of this.chips.values()) chip.setAttribute("aria-pressed", "false");
  }

  private chip(value: string, label: string): HTMLElement {
    const button = el("button", { type: "button", class: "secondary chip", "aria-pressed": "false" }, label);
    button.addEventListener("click", () => {
      if (!this.modes.delete(value)) this.modes.add(value);
      button.setAttribute("aria-pressed", String(this.modes.has(value)));
      this.onChange();
    });
    this.chips.set(value, button);
    return button;
  }

  private setText(text: string): void {
    this.text = text.trim().toLowerCase();
    this.onChange();
  }

  get active(): boolean {
    return this.text !== "" || this.modes.size > 0 || this.ids !== null;
  }

  matches(row: ViewRow): boolean {
    if (this.ids && !this.ids.has(row.id)) return false;
    if (this.modes.size > 0 && !this.modes.has(row.values["mode"] ?? "")) return false;
    return this.text === "" || haystack(row).includes(this.text);
  }

  showCounts(shown: number, total: number): void {
    this.summary.textContent = `Showing ${shown} of ${total}${this.ids ? " (selection)" : ""}`;
    this.clearButton.hidden = !this.active;
  }
}
