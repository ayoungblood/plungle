// The codeplug editor: an accessible tab list (Channels, Zones, Scan lists, Talkgroups, Talkgroup
// lists, Config, Problems) over panels that are built the first time they are opened, so a
// large codeplug only pays for the grids the user looks at.
import { el, setChildren } from "../dom";
import type { ItemKind } from "../editor-types";
import { plural } from "../format";
import type { Diagnostic } from "../types";
import { ConfigTab, type ConfigHost } from "./config-tab";
import { COUNT_KEY, GRID_KINDS, KIND_LABEL } from "./kinds";
import { KindView, type KindViewHost } from "./kind-view";
import { ProblemsTab } from "./problems";
import type { EditorStore, SeverityCounts } from "./store";

export type TabId = (typeof GRID_KINDS)[number] | "config" | "problems";

const TABS: TabId[] = [...GRID_KINDS, "config", "problems"];

export interface EditorHost extends KindViewHost, ConfigHost {
  /** Title of the Problems report, e.g. `plungle 0.2.0 problems in "my codeplug"`. */
  problemsTitle(): string;
  /** Describes what validation covers, e.g. "the bandplan and the Anytone limits". */
  checkedAgainst(): string;
}

interface TabParts {
  button: HTMLButtonElement;
  panel: HTMLElement;
  built: boolean;
}

let editorCount = 0;

export class Editor {
  readonly element: HTMLElement;
  private readonly uid = `editor-${editorCount++}`;
  private readonly tabs = new Map<TabId, TabParts>();
  private readonly views = new Map<ItemKind, KindView>();
  private config: ConfigTab | null = null;
  private readonly problems: ProblemsTab;
  private problemsStale = true;
  private active: TabId = "channel";

  constructor(
    private readonly store: EditorStore,
    private readonly host: EditorHost,
  ) {
    const list = el("div", { class: "tab-list", role: "tablist", "aria-label": "Codeplug" });
    this.element = el("div", { class: "editor" }, list);
    for (const id of TABS) {
      const button = el("button", {
        type: "button",
        role: "tab",
        id: `${this.uid}-tab-${id}`,
        "aria-controls": `${this.uid}-panel-${id}`,
        "aria-selected": "false",
        tabindex: "-1",
        class: "tab",
      });
      const panel = el("div", { role: "tabpanel", id: `${this.uid}-panel-${id}`, "aria-labelledby": button.id, class: "tab-panel" });
      panel.hidden = true;
      button.addEventListener("click", () => this.select(id));
      list.append(button);
      this.element.append(panel);
      this.tabs.set(id, { button, panel, built: false });
    }
    list.addEventListener("keydown", (e) => this.onTabKey(e));
    document.addEventListener("keydown", (e) => this.onShortcut(e));

    this.problems = new ProblemsTab({
      title: () => host.problemsTitle(),
      fileBase: () => store.source.name,
      onShow: (d) => this.showProblem(d),
    });

    store.subscribe((event) => {
      switch (event.type) {
        case "open":
          this.reset();
          break;
        case "close":
          this.reset();
          break;
        case "rows":
          // Every view hears it: a channel's name appears in zones, a talkgroup in channels.
          for (const view of this.views.values()) view.onStoreRows(event.kind, event.rows, event.removed);
          this.renderLabels();
          break;
        case "validation":
          for (const view of this.views.values()) view.onValidation();
          this.problemsStale = true;
          if (this.active === "problems") this.renderProblems();
          this.renderLabels();
          break;
      }
    });
    this.renderLabels();
  }

  // ---- Tabs -------------------------------------------------------------------------------

  select(id: TabId, focusTab = false): void {
    this.active = id;
    for (const [tabId, { button, panel }] of this.tabs) {
      const on = tabId === id;
      button.setAttribute("aria-selected", String(on));
      button.tabIndex = on ? 0 : -1;
      panel.hidden = !on;
    }
    this.build(id);
    if (focusTab) this.tabs.get(id)?.button.focus();
  }

  /** Ctrl/Cmd+D duplicates the selection of the tab that has the focus (not while typing in a field). */
  private onShortcut(e: KeyboardEvent): void {
    if (!this.store.isOpen || this.store.locked || !(e.ctrlKey || e.metaKey) || e.altKey || e.shiftKey || e.key.toLowerCase() !== "d") return;
    const target = e.target as HTMLElement | null;
    if (!target || !this.element.contains(target) || target.closest("dialog")) return;
    if (target.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName)) return;
    const kind: ItemKind | null = this.active === "config" ? "radio_id" : this.active === "problems" ? null : this.active;
    if (!kind) return;
    e.preventDefault(); // the browser's "bookmark this page"
    void this.view(kind).duplicate();
  }

  /** Builds a tab's panel the first time it is shown. */
  private build(id: TabId): void {
    const tab = this.tabs.get(id);
    if (!tab) return;
    if (id === "problems") {
      if (!tab.built) tab.panel.append(this.problems.element);
      tab.built = true;
      if (this.problemsStale) this.renderProblems();
      return;
    }
    if (tab.built || !this.store.isOpen) return;
    tab.built = true;
    if (id === "config") {
      this.config = new ConfigTab(this.store, this.host, this.view("radio_id"));
      tab.panel.append(this.config.element);
    } else {
      tab.panel.append(this.view(id).element);
    }
  }

  private onTabKey(e: KeyboardEvent): void {
    const index = TABS.indexOf(this.active);
    let next = index;
    if (e.key === "ArrowRight") next = (index + 1) % TABS.length;
    else if (e.key === "ArrowLeft") next = (index - 1 + TABS.length) % TABS.length;
    else if (e.key === "Home") next = 0;
    else if (e.key === "End") next = TABS.length - 1;
    else return;
    e.preventDefault();
    const id = TABS[next];
    if (id) this.select(id, true);
  }

  /** The view of a kind, created on first use (hooks for the next step attach to it). */
  view(kind: ItemKind): KindView {
    let view = this.views.get(kind);
    if (!view) {
      view = new KindView(kind, this.store, this.host);
      this.views.set(kind, view);
    }
    return view;
  }

  /** A different working copy (or none): drop every grid; they are rebuilt when shown. */
  private reset(): void {
    this.views.clear();
    this.config = null;
    for (const { panel } of this.tabs.values()) {
      if (panel.contains(this.problems.element)) continue;
      setChildren(panel);
    }
    for (const [id, tab] of this.tabs) if (id !== "problems") tab.built = false;
    this.problemsStale = true;
    this.select("channel");
    this.renderLabels();
  }

  // ---- Problems ---------------------------------------------------------------------------

  private renderProblems(): void {
    this.problemsStale = false;
    this.problems.set(this.store.validation, this.host.checkedAgainst());
  }

  /** The Checked-against text can change without a validation change; redraw if shown. */
  refreshProblems(): void {
    this.problemsStale = true;
    if (this.active === "problems") this.renderProblems();
  }

  private showProblem(d: Diagnostic): void {
    const item = d.location?.item;
    if (!item || item.kind === "band") return;
    this.jumpTo(item.kind, item.id, d.location?.field);
  }

  /** Switches to the item's tab and puts the focus on it (and on the field, if given). */
  jumpTo(kind: ItemKind, id: string, field?: string): void {
    this.select(kind === "radio_id" ? "config" : kind);
    if (!this.view(kind).grid.scrollToId(id, field)) {
      this.host.setStatus(`That ${KIND_LABEL[kind].singular} is not shown in the table (it may have been deleted).`);
    }
  }

  // ---- Labels -----------------------------------------------------------------------------

  private renderLabels(): void {
    const counts = this.store.counts;
    for (const [id, { button }] of this.tabs) {
      if (id === "problems") {
        const total = this.store.totalProblems();
        const n = total.error + total.warning + total.info;
        setChildren(button, ...this.label("Problems", this.store.isOpen ? String(n) : null, total));
      } else {
        const kind: ItemKind = id === "config" ? "radio_id" : id;
        const count = counts ? String(counts[COUNT_KEY[kind]]) : null;
        const name = id === "config" ? "Config" : KIND_LABEL[kind].plural;
        const title = id === "config" ? `Config: ${plural(counts?.radio_ids ?? 0, "radio ID")}` : "";
        setChildren(button, ...this.label(name, count, this.store.problemCounts(kind)));
        if (title) button.title = title;
      }
    }
  }

  private label(name: string, count: string | null, problems: SeverityCounts): (Node | string)[] {
    const nodes: (Node | string)[] = [el("span", { class: "tab-name" }, name)];
    if (count !== null) nodes.push(" ", el("span", { class: "tab-count" }, `(${count})`));
    for (const [severity, glyph, word] of [
      ["error", "✖", "error"],
      ["warning", "▲", "warning"],
    ] as const) {
      const n = problems[severity];
      if (n === 0) continue;
      nodes.push(
        " ",
        el("span", { class: `badge sev-${severity} tab-badge` }, el("span", { "aria-hidden": "true" }, `${glyph} ${n}`), el("span", { class: "visually-hidden" }, plural(n, word))),
      );
    }
    return nodes;
  }
}
