// The Load and Export tabs above the editor. Choosing the selected tab again collapses the area
// so the editor can use the screen; any tab opens it again.
import { el } from "../dom";

export type TopTab = "load" | "export";

export class TopTabs {
  private current: TopTab | null = "load";

  constructor(
    private readonly tabs: Record<TopTab, { button: HTMLButtonElement; panel: HTMLElement }>,
  ) {
    for (const [id, { button }] of Object.entries(tabs) as [TopTab, { button: HTMLButtonElement }][]) {
      button.addEventListener("click", () => this.select(this.current === id ? null : id));
      button.addEventListener("keydown", (e) => {
        if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
        const other: TopTab = id === "load" ? "export" : "load";
        if (tabs[other].button.disabled) return;
        e.preventDefault();
        this.select(other);
        tabs[other].button.focus();
      });
    }
    this.select(this.current);
  }

  /** Shows a tab's panel, or collapses the area with `null`. */
  select(id: TopTab | null): void {
    this.current = id;
    for (const [tab, { button, panel }] of Object.entries(this.tabs) as [TopTab, { button: HTMLButtonElement; panel: HTMLElement }][]) {
      button.setAttribute("aria-selected", String(tab === id));
      // With the area collapsed, the first tab stays the one tab stop.
      button.tabIndex = tab === id || (id === null && tab === "load") ? 0 : -1;
      panel.hidden = tab !== id;
    }
  }

  setEnabled(id: TopTab, enabled: boolean): void {
    this.tabs[id].button.disabled = !enabled;
    if (!enabled && this.current === id) this.select("load");
  }

  get selected(): TopTab | null {
    return this.current;
  }
}

/** Replaces the badge text next to a tab name (e.g. problems found while reading). */
export function setBadge(node: HTMLElement, severityClass: string | null, text: string): void {
  node.replaceChildren();
  if (!severityClass) return;
  node.append(el("span", { class: `badge ${severityClass} tab-badge` }, text));
}
