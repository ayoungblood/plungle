// The toolbar of a tab: Add, Duplicate, Delete, Edit selected, Open, Move, "Add to zone..." and so
// on, the selection count, and the quick filter. It only draws buttons and reports clicks; the
// KindView does the work.
import { el } from "../dom";
import type { ItemKind } from "../editor-types";
import { QuickFilter } from "./filter";
import { KIND_LABEL } from "./kinds";

export type MoveTarget = "top" | "bottom" | "position";

export interface ToolbarActions {
  add(): void;
  duplicate(withMembership: boolean): void;
  remove(): void;
  edit(): void;
  open(): void;
  move(target: MoveTarget): void;
  addToGroup(groupKind: ItemKind): void;
  filterChanged(): void;
  selectMatching(): void;
  findReplace(): void;
}

/** Where selected items can be added, by kind of item. */
const GROUPS: Partial<Record<ItemKind, { kind: ItemKind; label: string }[]>> = {
  channel: [
    { kind: "zone", label: "Add to zone..." },
    { kind: "scan_list", label: "Add to scan list..." },
  ],
  talkgroup: [{ kind: "talkgroup_list", label: "Add to talkgroup list..." }],
};

/** What "also add copies to the same groups" means, by kind (absent: the kind is in no group). */
const COPY_GROUPS: Partial<Record<ItemKind, string>> = {
  channel: "Also add copies to the same zones and scan lists",
  talkgroup: "Also add copies to the same talkgroup lists",
};

let toolbarCount = 0;

export class KindToolbar {
  readonly element: HTMLElement;
  readonly filter: QuickFilter;

  private readonly uid = `kind-toolbar-${toolbarCount++}`;
  private readonly needsSelection: HTMLButtonElement[] = [];
  private readonly openButton: HTMLButtonElement;
  private readonly count = el("span", { class: "selection-count" });
  private readonly copyBox = el("input", { type: "checkbox", id: `${this.uid}-copy` });

  constructor(kind: ItemKind, actions: ToolbarActions) {
    const label = KIND_LABEL[kind];
    const button = (text: string, onClick: () => void, title = "", needsSelection = true): HTMLButtonElement => {
      const b = el("button", { type: "button", class: "secondary" }, text);
      if (title) b.title = title;
      b.addEventListener("click", onClick);
      if (needsSelection) this.needsSelection.push(b);
      return b;
    };

    const add = button("Add...", actions.add, `Add a ${label.singular}`, false);
    const duplicate = button("Duplicate", () => actions.duplicate(this.copyBox.checked), "Duplicate (Ctrl+D)");
    const remove = button("Delete", actions.remove, "Delete (Delete key); the notice that follows offers Undo");
    const edit = button("Edit selected...", actions.edit, "Set a field on all selected items");
    this.openButton = button("Open", actions.open, "Open the form of the selected (or focused) item", false);
    const selectMatching = button("Select matching...", actions.selectMatching, "Select items by criteria (Ctrl/Cmd+Shift+F)", false);
    const findReplace = button("Find and replace...", actions.findReplace, `Replace text in ${label.singular} names`, false);
    const groupButtons = (GROUPS[kind] ?? []).map((g) => button(g.label, () => actions.addToGroup(g.kind)));
    const copyText = COPY_GROUPS[kind];
    const more = el(
      "details",
      { class: "more-tools" },
      el("summary", {}, "More"),
      el(
        "div",
        { class: "more-actions" },
        this.moveMenu(actions),
        ...groupButtons,
        selectMatching,
        findReplace,
        copyText && el("span", { class: "copy-option" }, this.copyBox, el("label", { for: this.copyBox.id }, copyText)),
      ),
    );
    more.addEventListener("click", (event) => {
      const target = event.target instanceof Element ? event.target.closest("button") : null;
      if (target && !target.hasAttribute("aria-haspopup")) {
        more.open = false;
        more.querySelector("summary")?.focus();
      }
    }, { capture: true });
    more.addEventListener("keydown", (event) => {
      if (event.key !== "Escape" || !more.open) return;
      event.stopPropagation();
      more.open = false;
      more.querySelector("summary")?.focus();
    });
    more.addEventListener("focusout", (event) => {
      if (event.relatedTarget instanceof Node && !more.contains(event.relatedTarget)) more.open = false;
    });

    this.filter = new QuickFilter(kind, label.plural, actions.filterChanged);
    this.element = el(
      "div",
      { class: "kind-toolbar", role: "toolbar", "aria-label": `${label.plural} actions` },
      el("div", { class: "toolbar-row" }, add, duplicate, remove, edit, this.openButton, more),
      el("div", { class: "toolbar-row" }, this.filter.element, this.count),
    );
    this.update(0, false);
  }

  /** A button that opens a small list: Move to top, to bottom, to a position. */
  private moveMenu(actions: ToolbarActions): HTMLElement {
    const toggle = el("button", { type: "button", class: "secondary", "aria-haspopup": "true", "aria-expanded": "false" }, "Move");
    this.needsSelection.push(toggle);
    const menu = el("div", { class: "move-menu", role: "group", "aria-label": "Move selected" });
    const close = () => {
      menu.hidden = true;
      toggle.setAttribute("aria-expanded", "false");
    };
    menu.hidden = true;
    for (const [target, text] of [["top", "To top"], ["bottom", "To bottom"], ["position", "To position..."]] as const) {
      const item = el("button", { type: "button", class: "secondary" }, text);
      item.addEventListener("click", () => {
        close();
        actions.move(target);
      });
      menu.append(item);
    }
    toggle.addEventListener("click", () => {
      menu.hidden = !menu.hidden;
      toggle.setAttribute("aria-expanded", String(!menu.hidden));
      if (!menu.hidden) menu.querySelector("button")?.focus();
    });
    const wrapper = el("span", { class: "move-wrapper" }, toggle, menu);
    wrapper.addEventListener("keydown", (e) => {
      if (e.key === "Escape" && !menu.hidden) {
        e.stopPropagation();
        close();
        toggle.focus();
      }
    });
    // Tabbing or clicking away closes the list.
    wrapper.addEventListener("focusout", (e) => {
      if (!wrapper.contains(e.relatedTarget as Node | null)) close();
    });
    return wrapper;
  }

  /** The "also add copies to the same groups" checkbox. */
  get copyToGroups(): boolean {
    return this.copyBox.checked;
  }

  update(selected: number, canOpen: boolean): void {
    for (const b of this.needsSelection) b.disabled = selected === 0;
    this.openButton.disabled = !canOpen;
    this.count.textContent = `${selected} selected`;
  }
}
