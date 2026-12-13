// A grid for one kind of item, wired to the store: rows and problem marks come from the store,
// edits go back to it as commands. Used for the Channels, Zones, Scan lists, Talkgroups, and
// Talkgroup lists tabs, and for Radio IDs in the Config tab.
//
// Around the grid: a toolbar (add, duplicate, delete, bulk edit, move, add to a group, quick
// filter), a banner while the view is sorted, and a side column holding the item form and, for
// groups, the member editor. What the user sees is the codeplug order, sorted by the core when a
// column sort is on, then narrowed by the quick filter (`applyOrder`).
import { el, setChildren } from "../dom";
import type { Applied, Edit, ItemKind, ViewRow } from "../editor-types";
import { plural } from "../format";
import { Grid } from "../grid/grid";
import { openAddForm } from "./add-form";
import { openBulkForm } from "./bulk-form";
import { fieldBlock, openDialog } from "./dialogs";
import { openGroupPicker, type GroupChoice } from "./group-picker";
import { openReplaceDialog } from "./replace-dialog";
import { openSelectDialog, type SelectAction } from "./select-dialog";
import { ItemForm } from "./item-form";
import { KindToolbar, type MoveTarget } from "./kind-toolbar";
import { KIND_LABEL } from "./kinds";
import { MembersEditor } from "./members";
import type { EditorStore } from "./store";

export interface KindViewHost {
  /** Reports a failure that has no cell to show it in (a refused Delete, a lost worker). */
  setStatus(message: string): void;
  /** Runs a store command so internal errors reach the crash banner; undefined if it failed. */
  guard<T>(task: () => Promise<T>): Promise<T | undefined>;
}

const INTERNAL_ERROR = "plungle hit an internal error; see the message at the top of the page.";

/** The message of the first error in a refused command, for the cell editor. */
export function firstError(applied: { ok: boolean; diagnostics: { severity: string; message: string }[] }): string {
  return applied.diagnostics.find((d) => d.severity === "error")?.message ?? "That change was not accepted.";
}

/** For groups: the kind of their members. */
const MEMBER_KIND: Partial<Record<ItemKind, ItemKind>> = { zone: "channel", scan_list: "channel", talkgroup_list: "talkgroup" };
/** Kinds whose duplicates can join the groups of their originals. */
const CAN_JOIN_GROUPS: ItemKind[] = ["channel", "talkgroup"];

export class KindView {
  readonly element: HTMLElement;
  readonly grid: Grid;
  readonly toolbar: HTMLElement;
  /** Beside the grid: the item form and the member editor. Hidden while empty. */
  readonly side = el("div", { class: "kind-side" });

  private readonly bar: KindToolbar;
  private readonly itemForm: ItemForm;
  private readonly members: MembersEditor | null;
  private readonly banner = el("div", { class: "kind-banner", role: "status", "aria-live": "polite" });
  private readonly singular: string;

  private sort: { field: string; descending: boolean } | null = null;
  /** The core's order for `sort` (all ids of the kind); null when not sorted. */
  private sortedOrder: string[] | null = null;
  private sortSeq = 0;
  /** Resolves when the latest sort has been applied, so a new row is found in the sorted order. */
  private settled: Promise<void> = Promise.resolve();
  /** The ids the grid shows, after sorting and filtering. */
  private visible: string[] = [];

  constructor(
    readonly kind: ItemKind,
    private readonly store: EditorStore,
    private readonly host: KindViewHost,
  ) {
    const label = KIND_LABEL[kind];
    this.singular = label.singular;
    this.banner.hidden = true;

    this.bar = new KindToolbar(kind, {
      add: () => this.add(),
      duplicate: (withMembership) => void this.duplicate(withMembership),
      remove: () => void this.deleteItems(this.selectedIds()),
      edit: () => this.edit(),
      open: () => this.openFromToolbar(),
      move: (target) => this.moveSelected(target),
      addToGroup: (groupKind) => this.addToGroup(groupKind),
      filterChanged: () => this.applyOrder(),
      selectMatching: () => void this.selectMatching(),
      findReplace: () => this.findReplace(),
    });
    this.toolbar = this.bar.element;

    this.grid = new Grid({
      columns: store.fields[kind],
      label: label.plural,
      referenceOptions: (referred) => this.referenceOptions(referred),
      problemFor: (id, field) => store.problemFor(kind, id, field),
      onEdit: async (ids, field, value) => {
        const { error } = await this.send({ op: "set", kind, ids, field, value });
        return error;
      },
      onDeleteRequest: (ids) => void this.deleteItems(ids),
      onSortRequest: (field, descending) => void this.setSort(field, descending),
      onMove: async (ids, to) => {
        const { error } = await this.send({ op: "move", kind, ids, to });
        if (error) host.setStatus(error);
      },
      onOpenItem: (id) => this.openItem(id, document.activeElement as HTMLElement | null),
      onSelectionChange: () => this.selectionChanged(),
      onFocusRow: () => this.selectionChanged(),
      onError: (message) => host.setStatus(message),
    });
    this.grid.setRows(store.getRows(kind));

    this.itemForm = new ItemForm(kind, store.fields[kind], {
      getRow: (id) => store.getRow(kind, id),
      referenceOptions: (referred) => this.referenceOptions(referred),
      problems: (id) => store.validation.filter((d) => d.location?.item?.kind === kind && d.location.item.id === id),
      set: async (id, field, value) => (await this.send({ op: "set", kind, ids: [id], field, value })).error,
      neighbor: (id, delta) => this.visible[this.visible.indexOf(id) + delta] ?? null,
      closed: (id, opener) => this.itemFormClosed(id, opener),
      setStatus: (message) => host.setStatus(message),
    });
    this.side.append(this.itemForm.element);

    const memberKind = MEMBER_KIND[kind];
    this.members = memberKind ? this.buildMembers(memberKind) : null;
    if (this.members) this.side.append(this.members.element);
    this.updateSide();

    this.element = el("div", { class: "kind-view" }, this.toolbar, this.banner, el("div", { class: "kind-body" }, this.grid.element, this.side));
    this.element.addEventListener("keydown", (e) => {
      // Ctrl/Cmd+Shift+F opens Select matching (not from inside the item form or other dialogs).
      if ((e.ctrlKey || e.metaKey) && e.shiftKey && e.key.toLowerCase() === "f" && !(e.target as Element).closest("dialog")) {
        e.preventDefault();
        void this.selectMatching();
      }
    });
    this.applyOrder();
  }

  // ---- Updates from the store -----------------------------------------------------------------

  /** Applies a store "rows" event (of any kind: other kinds change names and choices shown here). */
  onStoreRows(kind: ItemKind, rows: ViewRow[], removed: string[]): void {
    if (kind !== this.kind) {
      if (kind === MEMBER_KIND[this.kind]) this.members?.refresh();
      if (this.store.fields[this.kind].some((f) => f.reference === kind) && this.itemForm.isOpen) this.itemForm.refreshChoices();
      return;
    }
    this.grid.removeRows(removed);
    this.grid.updateRows(rows);
    if (this.sort) void this.resort();
    else this.applyOrder();
    this.members?.refresh();
    if (this.itemForm.isOpen) this.itemForm.refresh();
  }

  /** The validation changed: redraw the problem marks. */
  onValidation(): void {
    this.grid.refreshProblems();
    this.itemForm.refreshProblems();
  }

  // ---- What is shown: sort, then filter ---------------------------------------------------------

  private applyOrder(): void {
    const { store, kind } = this;
    const base = this.sortedOrder ? this.sortedOrder.filter((id) => store.getRow(kind, id)) : store.order(kind);
    const shown = this.bar.filter.active ? base.filter((id) => this.matchesFilter(id)) : base;
    this.visible = shown;
    // The grid drops selected rows that are now hidden, so actions only affect rows that are shown.
    this.grid.setVisibleOrder(shown);
    // Dragging and Alt+Arrow move rows by their place in the grid, which is the codeplug order only
    // when nothing is sorted or filtered.
    this.grid.setReorderEnabled(!this.sort && !this.bar.filter.active);
    this.bar.filter.showCounts(shown.length, store.order(kind).length);
    this.selectionChanged();
  }

  private matchesFilter(id: string): boolean {
    const row = this.store.getRow(this.kind, id);
    return !!row && this.bar.filter.matches(row);
  }

  private async setSort(field: string | null, descending: boolean): Promise<void> {
    this.sort = field === null ? null : { field, descending };
    if (!this.sort) {
      this.sortSeq++;
      this.sortedOrder = null;
      this.applyOrder();
      this.showBanner();
      return;
    }
    await this.resort();
  }

  /** Asks the core for the order of the current sort (typed values, never compared here). */
  private resort(): Promise<void> {
    const sort = this.sort;
    if (!sort) return Promise.resolve();
    const seq = ++this.sortSeq;
    this.settled = (async () => {
      const ids = await this.host.guard(() => this.store.sortedIds(this.kind, sort.field, sort.descending));
      if (!ids || seq !== this.sortSeq) return; // a newer sort or Clear sort replaced this one
      this.sortedOrder = ids;
      this.applyOrder();
      this.showBanner();
    })();
    return this.settled;
  }

  private showBanner(): void {
    const sort = this.sort;
    if (!sort) {
      this.banner.hidden = true;
      setChildren(this.banner);
      return;
    }
    const column = this.store.fields[this.kind].find((f) => f.key === sort.field)?.label ?? sort.field;
    const clear = el("button", { type: "button", class: "secondary" }, "Clear sort");
    clear.addEventListener("click", () => {
      this.clearSort();
      this.grid.focus();
    });
    const make = el("button", { type: "button", class: "secondary" }, `Make this the ${this.singular} order`);
    make.addEventListener("click", () => void this.makeSortTheOrder());
    setChildren(this.banner, `Sorted by ${column} (${sort.descending ? "descending" : "ascending"}). The codeplug order is unchanged. `, make, clear);
    this.banner.hidden = false;
  }

  private clearSort(): void {
    this.grid.setSort(null);
    void this.setSort(null, false);
  }

  /** Writes the sorted order into the codeplug (one undo step), then shows the plain order. */
  private async makeSortTheOrder(): Promise<void> {
    await this.settled;
    const order = this.sortedOrder;
    if (!order) return;
    const { error } = await this.send({ op: "reorder", kind: this.kind, order });
    if (error) {
      this.host.setStatus(error);
      return;
    }
    this.clearSort();
    this.host.setStatus(`The ${this.singular} order now follows the sort.`);
    this.grid.focus();
  }

  // ---- Commands ---------------------------------------------------------------------------------

  /** Sends an edit; `error` is the core's message if it was refused. */
  private async send(edit: Edit): Promise<{ applied?: Applied; error: string | null }> {
    const applied = await this.host.guard(() => this.store.apply(edit));
    if (!applied) return { error: INTERNAL_ERROR };
    return { applied, error: applied.ok ? null : firstError(applied) };
  }

  /** The selected ids in codeplug order (the core keeps relative order, and this is what is meant). */
  private selectedIds(): string[] {
    return this.sorted(this.grid.getSelection());
  }

  private sorted(ids: string[]): string[] {
    const index = (id: string) => this.store.getRow(this.kind, id)?.index ?? 0;
    return ids.filter((id) => this.store.getRow(this.kind, id)).sort((a, b) => index(a) - index(b));
  }

  /** The selection, or the focused row if nothing is selected (as the Delete key does). */
  private actionIds(): string[] {
    const selected = this.selectedIds();
    const focused = this.grid.focusedId();
    return selected.length > 0 ? selected : focused ? [focused] : [];
  }

  /** New items select themselves and scroll into view, once the grid has them in order. */
  private async reveal(ids: string[]): Promise<void> {
    if (ids.length === 0) return;
    await this.settled;
    this.grid.select(ids);
    const first = ids[0];
    if (first !== undefined && !this.grid.scrollToId(first)) {
      this.host.setStatus(`The ${plural(ids.length, this.singular)} you added or moved ${ids.length === 1 ? "is" : "are"} hidden by the filter.`);
    }
  }

  private async deleteItems(ids: string[]): Promise<void> {
    if (ids.length === 0) return;
    const { error } = await this.send({ op: "delete", kind: this.kind, ids });
    if (error) this.host.setStatus(error);
    this.grid.focus(); // the button that was pressed is disabled now that nothing is selected
  }

  private add(): void {
    // Insert after the last selected row, or the focused row; at the end if there is neither.
    const anchor = this.selectedIds().at(-1) ?? this.grid.focusedId();
    const index = anchor ? this.store.getRow(this.kind, anchor)?.index : undefined;
    let created: string[] = [];
    openAddForm(this.kind, {
      fields: this.store.fields[this.kind],
      add: async (values) => {
        const edit: Edit = { op: "add", kind: this.kind, values, ...(index === undefined ? {} : { at: index + 1 }) };
        const { applied, error } = await this.send(edit);
        created = applied?.created ?? [];
        return error;
      },
      afterClose: () => void this.reveal(created),
    });
  }

  /** Copies go right after their originals; `withMembership` (default: the toolbar checkbox) puts them in the same groups. */
  async duplicate(withMembership?: boolean): Promise<void> {
    const ids = this.actionIds();
    if (ids.length === 0) return;
    const join = CAN_JOIN_GROUPS.includes(this.kind) && (withMembership ?? this.bar.copyToGroups);
    const { applied, error } = await this.send({ op: "duplicate", kind: this.kind, ids, with_membership: join });
    if (error) this.host.setStatus(error);
    else if (applied) void this.reveal(applied.created);
  }

  private edit(): void {
    const rows = this.selectedIds().flatMap((id) => this.store.getRow(this.kind, id) ?? []);
    if (rows.length === 0) return;
    openBulkForm(`Edit ${plural(rows.length, this.singular)}`, this.store.fields[this.kind], rows, {
      referenceOptions: (referred) => this.referenceOptions(referred),
      apply: async (changes) => {
        const ids = rows.map((r) => r.id);
        const edits = changes.map(({ field, value }) => ({ op: "set" as const, kind: this.kind, ids, field, value }));
        const { applied, error } = await this.send({ op: "batch", edits });
        if (error === null) return null;
        return { message: error, field: applied?.diagnostics.find((d) => d.severity === "error")?.location?.field };
      },
    });
  }

  private moveSelected(target: MoveTarget): void {
    const ids = this.selectedIds();
    const total = this.store.order(this.kind).length;
    if (ids.length === 0) return;
    if (target === "top") void this.moveTo(ids, 0);
    else if (target === "bottom") void this.moveTo(ids, total - ids.length);
    else this.askPosition(ids, total);
  }

  private async moveTo(ids: string[], to: number): Promise<string | null> {
    const { error } = await this.send({ op: "move", kind: this.kind, ids, to });
    if (error) this.host.setStatus(error);
    else void this.reveal(ids);
    return error;
  }

  private askPosition(ids: string[], total: number): void {
    const input = el("input", { type: "text", inputmode: "numeric", autocomplete: "off", class: "field-control" });
    openDialog(
      {
        title: `Move ${plural(ids.length, this.singular)}`,
        intro: "The first moved item takes this place in the codeplug order; the others follow it.",
        body: fieldBlock(`Position (1 to ${total})`, input),
        submitLabel: "Move",
        onSubmit: async () => {
          const position = Number(input.value.trim());
          if (!Number.isInteger(position) || position < 1 || position > total) return `Enter a whole number from 1 to ${total}.`;
          const { error } = await this.send({ op: "move", kind: this.kind, ids, to: position - 1 });
          return error;
        },
        afterClose: () => void this.reveal(ids),
      },
      () => input,
    );
  }

  /** "Add to zone...": the selected items join an existing group or a new one. */
  private addToGroup(groupKind: ItemKind): void {
    const ids = this.selectedIds();
    if (ids.length === 0) return;
    openGroupPicker(groupKind, this.singular, ids.length, this.store.getRows(groupKind), async (choice: GroupChoice) => {
      if ("existing" in choice) return (await this.send({ op: "add_members", kind: groupKind, id: choice.existing, members: ids })).error;
      if (choice.newName === "") return "Enter a name for the new group.";
      // One edit, so one undo step.
      return (await this.send({ op: "add", kind: groupKind, values: { name: choice.newName }, members: ids })).error;
    });
  }

  // ---- Select matching, find and replace ---------------------------------------------------------

  private async selectMatching(): Promise<void> {
    const { store, kind } = this;
    // The bandplan can change between visits to the dialog, so ask each time.
    const bands = kind === "channel" ? await this.host.guard(() => store.bands()) : [];
    if (!bands) return;
    openSelectDialog({
      kind,
      singular: this.singular,
      fields: store.fields[kind],
      total: store.order(kind).length,
      bands,
      options: (referred) => this.referenceOptions(referred),
      select: (selection) => this.host.guard(() => store.select(selection)),
      hiddenBy: (ids) => {
        const shown = new Set(this.visible);
        return ids.filter((id) => !shown.has(id)).length;
      },
      apply: (ids, action) => this.applySelection(ids, action),
    });
  }

  /** Select, add to the selection, or show only the ids (a snapshot: later edits do not change it). */
  private applySelection(ids: string[], action: SelectAction): void {
    const n = plural(ids.length, this.singular);
    if (action === "only") {
      this.bar.filter.showOnly(ids);
      this.host.setStatus(`Showing only ${n}. Clear filter shows all again.`);
      this.grid.focus();
      return;
    }
    // Rows the filter hides cannot be selected, so the filter goes first (the dialog says so).
    if (ids.some((id) => !this.visible.includes(id))) this.bar.filter.clear();
    const before = action === "add" ? this.grid.getSelection() : [];
    this.grid.select([...new Set([...before, ...ids])]);
    this.host.setStatus(action === "add" ? `Added ${n} to the selection (${this.grid.getSelection().length} selected).` : `Selected ${n}.`);
    const first = ids[0];
    if (first !== undefined) this.grid.scrollToId(first);
    this.grid.focus();
  }

  private findReplace(): void {
    const named = (ids: string[]) => ids.map((id) => ({ id, name: this.store.getRow(this.kind, id)?.values["name"] ?? "" }));
    openReplaceDialog({
      kind: this.kind,
      singular: this.singular,
      selected: named(this.selectedIds()),
      visible: named(this.visible),
      replace: async ({ ids, find, replace, matchCase }) => {
        const { error } = await this.send({ op: "replace_in_names", kind: this.kind, ids, find, replace, match_case: matchCase });
        return error;
      },
    });
  }

  // ---- Item form --------------------------------------------------------------------------------

  private openFromToolbar(): void {
    const selected = this.selectedIds();
    const id = selected.length === 1 ? selected[0] : selected.length === 0 ? this.grid.focusedId() : null;
    if (id) this.openItem(id, document.activeElement as HTMLElement | null);
  }

  private openItem(id: string, opener: HTMLElement | null): void {
    this.side.hidden = false; // a modal dialog inside a hidden element would not show
    this.itemForm.open(id, opener);
  }

  private itemFormClosed(id: string, opener: HTMLElement | null): void {
    this.updateSide();
    // Grid cells are recycled while scrolling, so return to the row by id rather than to the cell.
    if (opener?.isConnected && !this.grid.element.contains(opener)) opener.focus();
    else if (!this.grid.scrollToId(id)) this.grid.focus();
  }

  private updateSide(): void {
    this.side.hidden = !this.itemForm.isOpen && !this.members;
  }

  // ---- Selection, focus, and members ------------------------------------------------------------

  private selectionChanged(): void {
    const selected = this.grid.getSelection();
    const canOpen = selected.length === 1 || (selected.length === 0 && this.grid.focusedId() !== null);
    this.bar.update(selected.length, canOpen);
    if (!this.members) return;
    // One selected group, or (with none selected) the focused one; several selected: ask to pick one.
    const group = selected.length === 1 ? selected[0] : selected.length === 0 ? this.grid.focusedId() : null;
    this.members.show(group ?? null);
  }

  private referenceOptions(referred: ItemKind): { value: string; label: string }[] {
    return this.store.getRows(referred).map((r) => ({ value: r.id, label: r.values["name"] || r.id }));
  }

  private buildMembers(memberKind: ItemKind): MembersEditor {
    const store = this.store;
    return new MembersEditor(
      {
        memberNoun: KIND_LABEL[memberKind].singular,
        getGroup: (id) => store.getRow(this.kind, id),
        getMember: (id) => store.getRow(memberKind, id),
        candidates: () => store.getRows(memberKind),
        setMembers: async (id, members) => (await this.send({ op: "set_members", kind: this.kind, id, members })).error,
        addMembers: async (id, members) => (await this.send({ op: "add_members", kind: this.kind, id, members })).error,
        setStatus: (message) => this.host.setStatus(message),
      },
      this.singular,
    );
  }
}
