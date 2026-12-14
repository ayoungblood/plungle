// An editable, virtualized data grid built from the core's field schema (FieldInfo[]).
//
// The grid does not own the data: the caller feeds it rows (setRows / updateRows / removeRows) and
// the order to show (setVisibleOrder, after its own filtering and sorting), and the grid reports
// user intent through callbacks (onEdit, onSortRequest, onMove, ...). Selection and the focused
// cell are keyed by row id, so they survive re-renders and reordering.
//
// Layout: one scroll container (role=grid) holding a sticky header row and a body whose height is
// rows x rowHeight. Only the rows in view (plus a few extra) exist in the DOM, absolutely positioned
// by `top`. The first three columns (checkbox, #, name) are sticky when scrolling sideways; see
// the "Grid" section of style.css. Column 0 is the selection checkbox, column 1 the position and
// drag handle, columns 2.. are the fields.
import { el, setChildren } from "../dom";
import type { FieldInfo, FieldOption, ItemKind, ViewRow } from "../editor-types";
import type { Severity } from "../types";
import { ReorderDrag } from "./drag";
import { createEditor, createToneList, type CellEditor } from "./editors";
import { Selection, idRange } from "./selection";

export interface GridOptions {
  columns: FieldInfo[];
  /** Accessible name of the grid, e.g. "Channels". */
  label: string;
  /** The choices for a `reference` field (items of `kind`); "None" is added if missing. */
  referenceOptions: (kind: ItemKind) => FieldOption[];
  /** Applies an edit; resolves to null on success or to the error message to show. */
  onEdit: (ids: string[], field: string, value: string) => Promise<string | null>;
  /** The worst problem on a cell, or on the whole row when `field` is omitted. */
  problemFor?: (id: string, field?: string) => Severity | null;
  onSelectionChange?: (ids: string[]) => void;
  /** `field` is null when the sort is switched off. */
  onSortRequest?: (field: string | null, descending: boolean) => void;
  /** `toIndex` is where the moved block starts in the resulting list. */
  onMove?: (ids: string[], toIndex: number) => void | Promise<void>;
  /** Open the item form (double-click or button in the # column, Shift+Enter). */
  onOpenItem?: (id: string) => void;
  /** The focused row changed (by keyboard or click). */
  onFocusRow?: (id: string) => void;
  /** Delete key: the selection, or the focused row if nothing is selected. */
  onDeleteRequest?: (ids: string[]) => void;
  /** An edit that has no editor to show its message in (toggling a checkbox) failed. */
  onError?: (message: string) => void;
}

const OVERSCAN = 6; // extra rows rendered above and below the view
const SEL_W = 40;
const POS_W = 76;
const COL_SELECT = 0;
const COL_POS = 1;
const FIRST_FIELD = 2; // the name column
/** Stands for the header row in the focus position (ids are never empty). */
const HEADER = "";

const SEVERITY_LABEL: Record<Severity, string> = { error: "Error", warning: "Warning", info: "Note" };
// Different shapes as well as colors, so severity does not depend on color vision.
const SEVERITY_GLYPH: Record<Severity, string> = { error: "✖", warning: "▲", info: "●" };
const SEVERITIES: Severity[] = ["error", "warning", "info"];

interface EditState {
  id: string;
  col: number;
  field: FieldInfo;
  cell: HTMLElement;
  editor: CellEditor;
  /** True while waiting for the core's answer. */
  busy: boolean;
  /** True once the user changed the value; only then does clicking away commit it. */
  touched: boolean;
  message: HTMLElement | null;
}

let gridCount = 0;

export class Grid {
  readonly element: HTMLElement;

  private readonly uid = `grid-${gridCount++}`;
  private readonly columns: FieldInfo[];
  private readonly colCount: number;
  private readonly widths: number[];
  private readonly lefts: number[];
  private readonly scroller: HTMLElement;
  private readonly header: HTMLElement;
  private readonly body: HTMLElement;
  private readonly live: HTMLElement;
  private readonly selectAll: HTMLInputElement;
  private readonly drag: ReorderDrag;

  private readonly rows = new Map<string, ViewRow>();
  private order: string[] = [];
  private indexOf = new Map<string, number>();
  private readonly selection = new Selection();

  /** Row elements currently in the DOM, by row id, and spare ones to reuse. */
  private readonly rendered = new Map<string, HTMLElement>();
  private readonly pool: HTMLElement[] = [];
  /** Rows whose data changed and whose cells must be redrawn. */
  private dirty = new Set<string>();

  private focusId = HEADER;
  private focusCol = FIRST_FIELD;
  /** Last position of the focused row, used if that row disappears. */
  private focusIndex = 0;
  private userFocused = false;
  /** The cell that currently has tabindex=0 (roving tabindex). */
  private tabbed: HTMLElement | null = null;

  private editing: EditState | null = null;
  private sort: { field: string; descending: boolean } | null = null;
  private reorderEnabled = false;
  private draggingIds = new Set<string>();
  private revealFocusOnOrder = false;
  private rowHeight = 26;

  constructor(private readonly options: GridOptions) {
    this.columns = options.columns;
    this.colCount = this.columns.length + 2;
    // Column widths come from the schema's suggested width in characters (about 8.5 px each).
    this.widths = [
      SEL_W,
      POS_W,
      ...this.columns.map((c) => Math.min(320, Math.round(Math.max(c.width ?? 10, c.label.length + 3) * 8.5) + 20)),
    ];
    this.lefts = [];
    let x = 0;
    for (const w of this.widths) {
      this.lefts.push(x);
      x += w;
    }

    this.header = el("div", { class: "grid-header", role: "row", "aria-rowindex": "1" });
    for (let col = 0; col < this.colCount; col++) this.header.append(this.makeHeaderCell(col));
    this.selectAll = this.header.querySelector("input") as HTMLInputElement;

    const dropLine = el("div", { class: "grid-drop-line" });
    dropLine.hidden = true;
    this.body = el("div", { class: "grid-body", role: "rowgroup" }, dropLine);
    this.scroller = el(
      "div",
      {
        class: "grid-scroll",
        role: "grid",
        "aria-label": options.label,
        "aria-multiselectable": "true",
        "aria-colcount": String(this.colCount),
        "aria-rowcount": "1",
      },
      this.header,
      this.body,
    );
    this.live = el("div", { class: "visually-hidden", role: "status", "aria-live": "polite" });
    this.element = el("div", { class: "grid" }, this.scroller, this.live, createToneList(`${this.uid}-tones`));
    const style = this.element.style;
    style.setProperty("--grid-width", `${x}px`);
    style.setProperty("--grid-sel-w", `${SEL_W}px`);
    style.setProperty("--grid-pos-w", `${POS_W}px`);

    this.drag = new ReorderDrag(this.scroller, this.body, dropLine, () => this.rowHeight, {
      enabled: () => this.reorderEnabled && !!this.options.onMove,
      order: () => this.order,
      idsFor: (id) => (this.selection.has(id) ? this.order.filter((o) => this.selection.has(o)) : [id]),
      dragging: (ids) => {
        this.draggingIds = new Set(ids);
        this.syncRowStates();
      },
      drop: (ids, slot) => this.dropRows(ids, slot),
    });

    this.scroller.addEventListener("scroll", () => this.render());
    this.scroller.addEventListener("click", (e) => this.onClick(e));
    this.scroller.addEventListener("dblclick", (e) => this.onDoubleClick(e));
    this.scroller.addEventListener("keydown", (e) => this.onKeyDown(e));
    this.scroller.addEventListener("pointerdown", (e) => this.onPointerDown(e));
    // The header reflects CSS density (including touch targets); virtual rows and dragging
    // must use the same height, without replacing the grid or losing the current edit.
    const resize = new ResizeObserver(() => {
      const height = this.header.getBoundingClientRect().height;
      if (height > 0 && height !== this.rowHeight) {
        const scrollTop = this.scroller.scrollTop * height / this.rowHeight;
        this.rowHeight = height;
        this.layout();
        this.scroller.scrollTop = scrollTop;
      }
      this.render();
    });
    resize.observe(this.scroller);
    resize.observe(this.header);
    this.layout();
  }

  // ---- Data from the caller ---------------------------------------------------------------

  /** Replaces all rows; they are shown in the given order until `setVisibleOrder` says otherwise. */
  setRows(rows: ViewRow[]): void {
    this.rows.clear();
    for (const r of rows) this.rows.set(r.id, r);
    this.order = rows.map((r) => r.id);
    this.dirty = new Set(this.rows.keys());
    this.reindex();
    this.pruneSelection();
    this.layout();
  }

  /** Adds or replaces rows by id. New ids appear once `setVisibleOrder` includes them. */
  updateRows(rows: ViewRow[]): void {
    for (const r of rows) {
      this.rows.set(r.id, r);
      this.dirty.add(r.id);
    }
    this.render();
  }

  removeRows(ids: string[]): void {
    const gone = new Set(ids);
    for (const id of gone) this.rows.delete(id);
    if (this.editing && gone.has(this.editing.id)) this.editing = null;
    this.order = this.order.filter((id) => !gone.has(id));
    this.reindex();
    this.pruneSelection();
    this.layout();
  }

  /** The ids to show, in order: the caller's filter and sort applied. Unknown ids are ignored. */
  setVisibleOrder(ids: string[]): void {
    this.order = ids.filter((id) => this.rows.has(id));
    this.reindex();
    this.pruneSelection();
    this.layout();
    if (this.revealFocusOnOrder) {
      this.revealFocusOnOrder = false;
      this.revealFocus();
    }
  }

  /** Redraws the problem marks; call after `problemFor` would answer differently. */
  refreshProblems(): void {
    for (const id of this.rendered.keys()) this.dirty.add(id);
    this.render();
  }

  // ---- State the caller can set and read --------------------------------------------------

  select(ids: string[]): void {
    const known = ids.filter((id) => this.indexOf.has(id)); // only rows that are shown
    this.selection.set(known);
    this.selection.anchor = known.at(-1) ?? null;
    this.selectionChanged();
  }

  getSelection(): string[] {
    return this.selection.toArray();
  }

  /** The row that has the focus (the last one focused), or null if none or the grid is empty. */
  focusedId(): string | null {
    return this.focusId !== HEADER && this.indexOf.has(this.focusId) ? this.focusId : null;
  }

  /** Shows the sort the caller applied (aria-sort); the grid never sorts by itself. */
  setSort(field: string | null, descending = false): void {
    this.sort = field === null ? null : { field, descending };
    this.header.querySelectorAll<HTMLElement>("[data-field]").forEach((cell) => {
      if (this.sort && cell.dataset.field === this.sort.field) {
        cell.setAttribute("aria-sort", this.sort.descending ? "descending" : "ascending");
      } else cell.removeAttribute("aria-sort");
    });
  }

  /** Dragging and Alt+Arrow moves are off by default; turn off while sorted or filtered. */
  setReorderEnabled(enabled: boolean): void {
    this.reorderEnabled = enabled;
    this.element.toggleAttribute("data-reorder", enabled);
  }

  /** Scrolls to a row, focuses its cell (`field`, or the name), and returns false if it is not shown. */
  scrollToId(id: string, field?: string): boolean {
    if (!this.indexOf.has(id)) return false;
    const found = field === undefined ? -1 : this.columns.findIndex((c) => c.key === field);
    this.focusCell(id, found < 0 ? FIRST_FIELD : found + FIRST_FIELD, true);
    return true;
  }

  /** Moves keyboard focus into the grid (to the current cell). */
  focus(): void {
    this.focusCell(this.focusId, this.focusCol);
  }

  // ---- Building and rendering -------------------------------------------------------------

  private makeCell(col: number, role: string): HTMLElement {
    const classes = ["grid-cell"];
    if (col === COL_SELECT) classes.push("grid-lead", "grid-sel");
    else if (col === COL_POS) classes.push("grid-lead", "grid-pos");
    else if (col === FIRST_FIELD) classes.push("grid-name");
    const field = this.columns[col - FIRST_FIELD];
    if (field && ["frequency", "offset", "power", "timeout", "squelch", "number"].includes(field.type)) {
      classes.push("grid-cell-numeric");
    }
    const cell = el("div", {
      class: classes.join(" "),
      role,
      tabindex: "-1",
      "aria-colindex": String(col + 1),
      "data-col": String(col),
    });
    cell.style.width = `${this.widths[col] ?? 0}px`;
    return cell;
  }

  private makeHeaderCell(col: number): HTMLElement {
    const cell = this.makeCell(col, "columnheader");
    cell.classList.add("grid-hcell");
    const field = this.columns[col - FIRST_FIELD];
    if (col === COL_SELECT) {
      cell.append(el("input", { type: "checkbox", tabindex: "-1", "aria-label": "Select all rows" }));
    } else if (col === COL_POS) {
      cell.append("#");
      cell.setAttribute("aria-label", "Position");
    } else if (field) {
      cell.dataset.field = field.key;
      cell.append(field.label);
      if (field.help) cell.title = field.help;
    }
    return cell;
  }

  private buildRow(): HTMLElement {
    const row = el("div", { class: "grid-row", role: "row" });
    for (let col = 0; col < this.colCount; col++) {
      const cell = this.makeCell(col, "gridcell");
      if (col === COL_SELECT) {
        cell.append(el("input", { type: "checkbox", tabindex: "-1", "aria-label": "Select row" }));
      }
      row.append(cell);
    }
    return row;
  }

  private reindex(): void {
    this.indexOf = new Map(this.order.map((id, i) => [id, i]));
  }

  /** Called when the number of rows or their order changed. */
  private layout(): void {
    const n = this.order.length;
    if (this.editing && !this.indexOf.has(this.editing.id)) this.editing = null; // its row is gone
    this.body.style.height = `${n * this.rowHeight}px`;
    this.scroller.setAttribute("aria-rowcount", String(n + 1));
    // Keep the focus on the same row if it is still shown; otherwise on its neighbour.
    if (this.focusId !== HEADER && !this.indexOf.has(this.focusId)) {
      this.focusId = this.order[Math.min(this.focusIndex, n - 1)] ?? HEADER;
    } else if (this.focusId === HEADER && !this.userFocused) {
      this.focusId = this.order[0] ?? HEADER; // so Tab lands on the first row, not the header
    }
    if (this.focusId !== HEADER) this.focusIndex = this.indexOf.get(this.focusId) ?? 0;
    this.render();
    this.syncHeaderCheckbox();
  }

  /** Creates, moves, and removes row elements so the visible window (plus the focused row) exists. */
  private render(): void {
    const hadFocus = this.scroller.contains(document.activeElement);
    const n = this.order.length;
    const viewHeight = this.scroller.clientHeight - this.rowHeight; // the sticky header covers one row
    // scrollTop is clamped lazily after the list shrinks, so clamp it here.
    const top = Math.min(this.scroller.scrollTop, Math.max(0, n * this.rowHeight - viewHeight));
    const first = Math.max(0, Math.floor(top / this.rowHeight) - OVERSCAN);
    const last = Math.min(n - 1, Math.ceil((top + viewHeight) / this.rowHeight) + OVERSCAN);
    const want = new Set<string>();
    for (let i = first; i <= last; i++) {
      const id = this.order[i];
      if (id !== undefined) want.add(id);
    }
    // The focused row always stays in the DOM so the grid keeps a tab stop while scrolled away.
    if (this.focusId !== HEADER && this.indexOf.has(this.focusId)) want.add(this.focusId);

    for (const [id, rowEl] of this.rendered) {
      if (want.has(id)) continue;
      rowEl.remove();
      this.rendered.delete(id);
      this.pool.push(rowEl);
    }
    for (const id of want) {
      const index = this.indexOf.get(id) ?? 0;
      let rowEl = this.rendered.get(id);
      let fill = this.dirty.has(id) && this.editing?.id !== id; // an open editor must not be redrawn
      if (!rowEl) {
        rowEl = this.pool.pop() ?? this.buildRow();
        this.rendered.set(id, rowEl);
        this.body.append(rowEl);
        fill = true;
      }
      if (rowEl.dataset.index !== String(index)) {
        rowEl.dataset.index = String(index);
        rowEl.setAttribute("aria-rowindex", String(index + 2));
      }
      rowEl.style.top = `${index * this.rowHeight}px`;
      rowEl.dataset.id = id;
      if (fill) {
        this.fillRow(rowEl, id);
        this.dirty.delete(id);
      }
      this.syncRowState(rowEl, id);
    }
    // Rows that are not on screen get filled when they are created; only an open editor's row waits.
    this.dirty = this.editing && this.dirty.has(this.editing.id) ? new Set([this.editing.id]) : new Set();

    // Roving tabindex: exactly one cell is a tab stop.
    const cell = this.cellEl(this.focusId, this.focusCol);
    if (this.tabbed && this.tabbed !== cell) this.tabbed.tabIndex = -1;
    if (cell) cell.tabIndex = 0;
    this.tabbed = cell ?? null;
    // If the focused element was removed or replaced, keep keyboard focus in the grid.
    if (hadFocus && !this.scroller.contains(document.activeElement)) cell?.focus({ preventScroll: true });
  }

  private rowName(row: ViewRow): string {
    const key = this.columns[0]?.key;
    return (key && row.cells[key]) || row.id;
  }

  /** Draws all cells of one row from its data. */
  private fillRow(rowEl: HTMLElement, id: string): void {
    const row = this.rows.get(id);
    if (!row) return;
    const rowSeverity = this.options.problemFor?.(id) ?? null;
    const pos = rowEl.children[COL_POS] as HTMLElement;
    setChildren(
      pos,
      rowSeverity && flag(rowSeverity, "in this row"),
      el("span", { class: "grid-num" }, String(row.index + 1)),
      this.options.onOpenItem &&
        el(
          "button",
          { type: "button", class: "grid-open", tabindex: "-1", title: "Open item form", "aria-label": `Open ${this.rowName(row)}` },
          "↗",
        ),
    );
    pos.classList.toggle("grid-pos-problem", rowSeverity !== null);
    this.columns.forEach((field, i) => {
      this.fillCell(rowEl.children[i + FIRST_FIELD] as HTMLElement, row, field);
    });
  }

  private fillCell(cell: HTMLElement, row: ViewRow, field: FieldInfo): void {
    const na = row.na.includes(field.key);
    const readOnly = !na && !this.canEdit(row, field);
    const severity = na ? null : (this.options.problemFor?.(row.id, field.key) ?? null);
    cell.classList.toggle("grid-cell-na", na);
    cell.classList.toggle("grid-cell-ro", readOnly);
    for (const s of SEVERITIES) cell.classList.toggle(`grid-problem-${s}`, s === severity);
    if (na) cell.setAttribute("aria-disabled", "true");
    else cell.removeAttribute("aria-disabled");
    if (readOnly) cell.setAttribute("aria-readonly", "true");
    else cell.removeAttribute("aria-readonly");
    if (severity) cell.title = `${SEVERITY_LABEL[severity]} in this cell`;
    else cell.removeAttribute("title");

    if (na) {
      setChildren(cell);
    } else if (field.type === "bool") {
      const on = row.values[field.key] === "true";
      setChildren(
        cell,
        severity && flag(severity),
        el("span", { class: "grid-check", "aria-hidden": "true" }, on ? "☑" : "☐"),
        el("span", { class: "visually-hidden" }, on ? "Yes" : "No"),
      );
    } else {
      setChildren(cell, severity && flag(severity), row.cells[field.key] ?? "");
    }
  }

  /** Selection, dragging, and editing classes of one row. */
  private syncRowState(rowEl: HTMLElement, id: string): void {
    const selected = this.selection.has(id);
    rowEl.classList.toggle("grid-row-selected", selected);
    rowEl.classList.toggle("grid-row-dragging", this.draggingIds.has(id));
    rowEl.classList.toggle("grid-row-editing", this.editing?.id === id);
    rowEl.setAttribute("aria-selected", String(selected));
    (rowEl.children[COL_SELECT]?.firstElementChild as HTMLInputElement).checked = selected;
  }

  private syncRowStates(): void {
    for (const [id, rowEl] of this.rendered) this.syncRowState(rowEl, id);
  }

  private syncHeaderCheckbox(): void {
    const count = this.order.filter((id) => this.selection.has(id)).length;
    this.selectAll.checked = count > 0 && count === this.order.length;
    this.selectAll.indeterminate = count > 0 && count < this.order.length;
  }

  private cellEl(id: string, col: number): HTMLElement | undefined {
    const rowEl = id === HEADER ? this.header : this.rendered.get(id);
    return rowEl?.children[col] as HTMLElement | undefined;
  }

  private announce(message: string): void {
    this.live.textContent = message;
  }

  // ---- Selection --------------------------------------------------------------------------

  /** Drops selected rows that are gone or hidden, so actions only ever affect rows the user can see. */
  private pruneSelection(): void {
    const stale = this.selection.toArray().filter((id) => !this.indexOf.has(id));
    if (stale.length === 0) return;
    this.selection.remove(stale);
    this.selectionChanged();
  }

  private selectionChanged(): void {
    this.syncRowStates();
    this.syncHeaderCheckbox();
    this.announce(`${this.selection.size} selected`);
    this.options.onSelectionChange?.(this.selection.toArray());
  }

  /** Select all visible rows, or clear them if they are all selected already. */
  private toggleAllVisible(): void {
    const all = this.order.length > 0 && this.order.every((id) => this.selection.has(id));
    if (all) this.selection.remove(this.order);
    else this.selection.add(this.order);
    this.selectionChanged();
  }

  /** Applies click modifiers to the selection; a plain click on a data cell leaves it alone. */
  private clickSelect(id: string, col: number, e: MouseEvent): void {
    if (e.shiftKey) {
      const anchor = this.selection.anchor ?? (this.focusId !== HEADER ? this.focusId : id);
      this.selection.set(idRange(this.order, anchor, id));
      this.selection.anchor = anchor;
    } else if (e.ctrlKey || e.metaKey || col === COL_SELECT) {
      this.selection.toggle(id);
      this.selection.anchor = id;
    } else if (col === COL_POS) {
      this.selection.set([id]);
      this.selection.anchor = id;
    } else return;
    this.selectionChanged();
  }

  // ---- Focus ------------------------------------------------------------------------------

  /** Moves the focused cell, scrolls it into view, and gives it keyboard focus. */
  private focusCell(id: string, col: number, center = false): void {
    const rowChanged = id !== this.focusId;
    this.focusId = id;
    this.focusCol = col;
    this.userFocused = true;
    if (id !== HEADER) {
      this.focusIndex = this.indexOf.get(id) ?? 0;
      this.reveal(this.focusIndex, col, center);
    }
    this.render();
    this.cellEl(id, col)?.focus({ preventScroll: true });
    if (rowChanged && id !== HEADER) this.options.onFocusRow?.(id);
  }

  /** Moves to row `row` (-1 = header) and column `col`, clamped to the grid. */
  private focusPos(row: number, col: number): void {
    const r = Math.max(-1, Math.min(this.order.length - 1, row));
    const c = Math.max(0, Math.min(this.colCount - 1, col));
    this.focusCell(r < 0 ? HEADER : (this.order[r] ?? HEADER), c);
  }

  private focusRow(): number {
    return this.focusId === HEADER ? -1 : (this.indexOf.get(this.focusId) ?? 0);
  }

  private revealFocus(): void {
    if (this.focusId === HEADER) return;
    this.reveal(this.focusIndex, this.focusCol);
    this.render();
  }

  /** Scrolls so the cell is visible and not hidden under the sticky header or columns. */
  private reveal(index: number, col: number, center = false): void {
    const s = this.scroller;
    const viewHeight = s.clientHeight - this.rowHeight;
    const top = index * this.rowHeight;
    if (center) s.scrollTop = top - (viewHeight - this.rowHeight) / 2;
    else if (top < s.scrollTop) s.scrollTop = top;
    else if (top + this.rowHeight > s.scrollTop + viewHeight) s.scrollTop = top + this.rowHeight - viewHeight;

    // On phones only the name column is sticky (see style.css).
    const wide = window.matchMedia("(min-width: 601px)").matches;
    const isSticky = col === FIRST_FIELD || (wide && col < FIRST_FIELD);
    if (isSticky) return;
    const stickyWidth = (wide ? SEL_W + POS_W : 0) + (this.widths[FIRST_FIELD] ?? 0);
    const left = this.lefts[col] ?? 0;
    const right = left + (this.widths[col] ?? 0);
    if (left < s.scrollLeft + stickyWidth) s.scrollLeft = left - stickyWidth;
    else if (right > s.scrollLeft + s.clientWidth) s.scrollLeft = right - s.clientWidth;
  }

  // ---- Mouse and touch --------------------------------------------------------------------

  /** The cell under an event and the row it is in (HEADER for the header row). */
  private cellOf(e: Event): { cell: HTMLElement; id: string; col: number } | null {
    const cell = (e.target as HTMLElement).closest<HTMLElement>(".grid-cell");
    const rowEl = cell?.parentElement;
    if (!cell || !rowEl || !this.scroller.contains(cell)) return null;
    const id = rowEl === this.header ? HEADER : (rowEl.dataset.id ?? "");
    return { cell, id, col: Number(cell.dataset.col) };
  }

  private onClick(e: MouseEvent): void {
    const target = e.target as HTMLElement;
    if (target.closest(".grid-editor, .grid-error-msg")) return;
    const hit = this.cellOf(e);
    if (!hit) return;
    const { id, col } = hit;
    if (target instanceof HTMLInputElement) {
      // We draw the checked state ourselves. A cancelled click restores the box's old state after
      // this handler returns, so draw it again then.
      e.preventDefault();
      setTimeout(() => this.syncRowStates(), 0);
    }

    if (id === HEADER) {
      this.focusCell(HEADER, col);
      this.headerAction(col);
      return;
    }
    this.clickSelect(id, col, e);
    this.focusCell(id, col);
    if (target.closest(".grid-open")) this.options.onOpenItem?.(id);
    else if (target.closest(".grid-check")) this.toggleBool(id, col);
  }

  private onDoubleClick(e: MouseEvent): void {
    const hit = this.cellOf(e);
    if (!hit || hit.id === HEADER || (e.target as HTMLElement).closest(".grid-editor")) return;
    if (hit.col === COL_POS) this.options.onOpenItem?.(hit.id);
    else if (hit.col >= FIRST_FIELD) this.startEdit(hit.id, hit.col);
  }

  private onPointerDown(e: PointerEvent): void {
    const hit = this.cellOf(e);
    if (!hit || hit.id === HEADER || hit.col !== COL_POS) return;
    if ((e.target as HTMLElement).closest("button")) return;
    this.drag.press(e, hit.id);
  }

  /** Header activation: select all (checkbox column) or cycle the sort (field columns). */
  private headerAction(col: number): void {
    if (col === COL_SELECT) {
      this.toggleAllVisible();
      return;
    }
    const field = this.columns[col - FIRST_FIELD];
    if (!field) return;
    // Ascending, then descending, then off.
    if (this.sort?.field !== field.key) this.setSort(field.key, false);
    else if (!this.sort.descending) this.setSort(field.key, true);
    else this.setSort(null);
    this.options.onSortRequest?.(this.sort?.field ?? null, this.sort?.descending ?? false);
  }

  // ---- Keyboard ---------------------------------------------------------------------------

  private onKeyDown(e: KeyboardEvent): void {
    if (this.editing || e.isComposing) return; // the editor handles its own keys
    // Only keys pressed on a cell itself; the checkbox and open button inside it keep their own.
    if (!(e.target as HTMLElement).classList.contains("grid-cell")) return;
    const { key } = e;
    const id = this.focusId;
    const col = this.focusCol;
    const row = this.focusRow();
    const mod = e.ctrlKey || e.metaKey;

    if (mod) {
      // Everything else with Ctrl/Cmd (undo, duplicate, ...) belongs to the page.
      if (e.altKey || e.shiftKey) return;
      if (key === "a" || key === "A") this.selectAllVisible();
      else if (key === "Home") this.focusPos(0, 0);
      else if (key === "End") this.focusPos(this.order.length - 1, this.colCount - 1);
      else return;
      e.preventDefault();
      return;
    }
    if (e.altKey) {
      if (key === "ArrowUp" || key === "ArrowDown") {
        e.preventDefault();
        this.moveRows(key === "ArrowUp" ? -1 : 1);
      }
      return;
    }

    switch (key) {
      case "ArrowUp":
      case "ArrowDown": {
        const delta = key === "ArrowUp" ? -1 : 1;
        if (e.shiftKey && id !== HEADER) this.extendSelection(delta);
        else this.focusPos(row + delta, col);
        break;
      }
      case "ArrowLeft":
        this.focusPos(row, col - 1);
        break;
      case "ArrowRight":
        this.focusPos(row, col + 1);
        break;
      case "Home":
        this.focusPos(row, 0);
        break;
      case "End":
        this.focusPos(row, this.colCount - 1);
        break;
      case "PageUp":
      case "PageDown": {
        const page = Math.max(1, Math.floor((this.scroller.clientHeight - this.rowHeight) / this.rowHeight) - 1);
        this.focusPos(Math.max(0, row) + (key === "PageUp" ? -page : page), col);
        break;
      }
      case "Enter":
        if (id === HEADER) this.headerAction(col);
        else if (e.shiftKey) this.options.onOpenItem?.(id);
        else this.activate(id, col);
        break;
      case " ":
        if (id === HEADER) this.headerAction(col);
        else if (col === COL_SELECT || e.shiftKey) this.toggleRowSelection(id);
        else if (!this.toggleBool(id, col)) this.startEdit(id, col, " ");
        break;
      case "F2":
        if (id !== HEADER) this.startEdit(id, col);
        break;
      case "Delete": {
        if (!this.options.onDeleteRequest) return;
        const ids = this.selection.size > 0 ? this.selection.toArray() : id === HEADER ? [] : [id];
        if (ids.length > 0) this.options.onDeleteRequest(ids);
        break;
      }
      default:
        // A printable character starts editing with that character.
        if (key.length === 1 && id !== HEADER && col >= FIRST_FIELD) this.startEdit(id, col, key);
        else return;
    }
    e.preventDefault();
  }

  private selectAllVisible(): void {
    this.selection.add(this.order);
    this.selectionChanged();
  }

  private toggleRowSelection(id: string): void {
    this.selection.toggle(id);
    this.selection.anchor = id;
    this.selectionChanged();
  }

  /** Shift+Up/Down: move focus and select the range from the anchor. */
  private extendSelection(delta: number): void {
    const anchor = this.selection.anchor ?? this.focusId;
    this.focusPos(this.focusRow() + delta, this.focusCol);
    this.selection.set(idRange(this.order, anchor, this.focusId));
    this.selection.anchor = anchor;
    this.selectionChanged();
  }

  /** Enter on a cell: the action of its column. */
  private activate(id: string, col: number): void {
    if (col === COL_SELECT) this.toggleRowSelection(id);
    else if (col === COL_POS) this.options.onOpenItem?.(id);
    else if (!this.toggleBool(id, col)) this.startEdit(id, col);
  }

  // ---- Moving rows ------------------------------------------------------------------------

  /** Alt+Up/Down: moves the selection (or the focused row) one place. */
  private moveRows(delta: -1 | 1): void {
    if (!this.reorderEnabled || !this.options.onMove || this.focusId === HEADER) return;
    const ids = this.selection.size > 0 ? this.order.filter((id) => this.selection.has(id)) : [this.focusId];
    const indexes = ids.map((id) => this.indexOf.get(id) ?? 0);
    const first = indexes[0];
    const last = indexes.at(-1);
    if (first === undefined || last === undefined) return;
    const to = delta < 0 ? first - 1 : last + 2 - ids.length;
    const clamped = Math.max(0, Math.min(this.order.length - ids.length, to));
    if (clamped === first && last - first + 1 === ids.length) return; // already at the edge
    // Scroll to the focused row if the new order arrives while the move is being handled.
    this.revealFocusOnOrder = true;
    void Promise.resolve(this.options.onMove(ids, clamped)).finally(() => (this.revealFocusOnOrder = false));
  }

  /** A drop into gap `slot` of the current order; converts it to the core's "block starts at". */
  private dropRows(ids: string[], slot: number): void {
    const indexes = ids.map((id) => this.indexOf.get(id) ?? 0);
    const first = Math.min(...indexes);
    const last = Math.max(...indexes);
    const to = slot - indexes.filter((i) => i < slot).length;
    if (to === first && last - first + 1 === ids.length) return; // dropped where it was
    this.options.onMove?.(ids, to);
  }

  // ---- Editing ----------------------------------------------------------------------------

  private canEdit(row: ViewRow, field: FieldInfo): boolean {
    return field.editable && field.type !== "derived" && !row.na.includes(field.key);
  }

  /** Toggles a bool cell; returns false if the cell is not an editable bool. */
  private toggleBool(id: string, col: number): boolean {
    const row = this.rows.get(id);
    const field = this.columns[col - FIRST_FIELD];
    if (!row || !field || field.type !== "bool") return false;
    if (this.canEdit(row, field)) {
      const next = row.values[field.key] === "true" ? "false" : "true";
      void this.send([id], field.key, next).then((error) => error !== null && this.reportError(error));
    }
    return true;
  }

  private reportError(message: string): void {
    this.announce(message);
    this.options.onError?.(message);
  }

  /** Calls onEdit, turning a thrown error into a message. */
  private async send(ids: string[], field: string, value: string): Promise<string | null> {
    try {
      return await this.options.onEdit(ids, field, value);
    } catch (e) {
      return e instanceof Error ? e.message : String(e);
    }
  }

  /** Opens the editor in a cell. `typed` is the character that started it, if any. */
  private startEdit(id: string, col: number, typed?: string): void {
    const row = this.rows.get(id);
    const field = this.columns[col - FIRST_FIELD];
    const cell = this.cellEl(id, col);
    if (this.editing || !row || !field || !cell || !this.canEdit(row, field)) return;
    if (field.type === "bool") return;

    const editor = createEditor(field, row.values[field.key] ?? "", typed, this.options.referenceOptions, `${this.uid}-tones`);
    const control: HTMLElement = editor.element;
    control.classList.add("grid-editor");
    control.setAttribute("aria-label", field.label);
    if (field.help) control.title = field.help;
    control.addEventListener("keydown", (e) => this.onEditorKey(e));
    control.addEventListener("input", () => {
      if (this.editing?.editor === editor) this.editing.touched = true;
      this.clearEditError();
    });
    control.addEventListener("focusout", () => {
      // Clicking elsewhere commits a value the user changed, like a spreadsheet. (Ignored while we
      // tear the editor down.) An untouched editor just closes.
      if (this.editing?.editor !== editor || !document.hasFocus()) return;
      if (this.editing.touched) void this.commit("none", false);
      else this.endEdit();
    });

    this.editing = { id, col, field, cell, editor, busy: false, touched: typed !== undefined && control instanceof HTMLInputElement, message: null };
    cell.classList.add("grid-cell-editing");
    this.rendered.get(id)?.classList.add("grid-row-editing");
    cell.replaceChildren(control);
    control.focus();
    if (control instanceof HTMLInputElement) {
      if (typed === undefined) control.select();
      else control.setSelectionRange(control.value.length, control.value.length);
    }
  }

  private onEditorKey(e: KeyboardEvent): void {
    if (e.isComposing) return;
    if (e.key === "Enter") {
      e.preventDefault();
      void this.commit("down", e.ctrlKey || e.metaKey);
    } else if (e.key === "Tab") {
      e.preventDefault();
      void this.commit(e.shiftKey ? "left" : "right", false);
    } else if (e.key === "Escape") {
      e.preventDefault();
      this.endEdit();
    }
  }

  /** Sends the value; on success closes the editor and moves, on failure shows the message. */
  private async commit(move: "none" | "down" | "left" | "right", all: boolean): Promise<void> {
    const ed = this.editing;
    if (!ed || ed.busy) return;
    const value = ed.editor.value();
    const unchanged = !all && value === (this.rows.get(ed.id)?.values[ed.field.key] ?? "");
    if (!unchanged) {
      // Ctrl/Cmd+Enter applies to the whole selection, if the edited row is part of it.
      const ids = all && this.selection.has(ed.id) ? this.selection.toArray() : [ed.id];
      ed.busy = true;
      ed.editor.element.setAttribute("aria-busy", "true");
      const error = await this.send(ids, ed.field.key, value);
      if (this.editing !== ed) return; // cancelled, or the row was removed, while waiting
      ed.busy = false;
      ed.editor.element.removeAttribute("aria-busy");
      if (error !== null) {
        this.showEditError(ed, error);
        return;
      }
    }
    this.endEdit();
    if (move === "down") this.focusPos(this.focusRow() + 1, this.focusCol);
    else if (move === "right") this.focusPos(this.focusRow(), this.focusCol + 1);
    else if (move === "left") this.focusPos(this.focusRow(), this.focusCol - 1);
  }

  /** Closes the editor (committed or cancelled) and redraws its cell from the row data. */
  private endEdit(): void {
    const ed = this.editing;
    if (!ed) return;
    this.editing = null; // first, so the focusout caused by removing the editor does nothing
    ed.cell.classList.remove("grid-cell-editing");
    this.dirty.add(ed.id);
    this.render(); // redraws the cell and keeps keyboard focus in the grid
  }

  /** Shows the core's message under the editor; the editor stays open. */
  private showEditError(ed: EditState, message: string): void {
    const control = ed.editor.element;
    if (!ed.message) {
      ed.message = el("div", { class: "grid-error-msg", role: "alert", id: `${this.uid}-edit-error` });
      ed.cell.append(ed.message);
    }
    ed.message.textContent = message;
    control.setAttribute("aria-invalid", "true");
    control.setAttribute("aria-describedby", ed.message.id);
    ed.message.scrollIntoView({ block: "nearest" });
  }

  /** Typing again after an error removes the message; the next commit shows a new one if needed. */
  private clearEditError(): void {
    const ed = this.editing;
    if (!ed?.message) return;
    ed.message.remove();
    ed.message = null;
    ed.editor.element.removeAttribute("aria-invalid");
    ed.editor.element.removeAttribute("aria-describedby");
  }
}

/** A problem marker: a shape for sighted users and hidden text for screen readers. */
function flag(severity: Severity, where?: string): HTMLElement {
  return el(
    "span",
    { class: `grid-flag grid-flag-${severity}` },
    el("span", { "aria-hidden": "true" }, SEVERITY_GLYPH[severity]),
    el("span", { class: "visually-hidden" }, where ? `${SEVERITY_LABEL[severity]} ${where}. ` : `${SEVERITY_LABEL[severity]}: `),
  );
}
