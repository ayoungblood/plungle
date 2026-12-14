// Drag-to-reorder with pointer events (mouse, pen, and touch). The grid starts a drag on
// pointerdown in the # column; nothing happens until the pointer has moved a few pixels, so plain
// clicks still work. The pointer is captured by the scroller so the drag survives the row
// elements being re-rendered while the list auto-scrolls.

export interface DragHost {
  enabled(): boolean;
  order(): string[];
  /** The ids that move when row `id` is dragged (the selection if `id` is in it). */
  idsFor(id: string): string[];
  /** Called with the ids being dragged, and with null when the drag ends (for styling). */
  dragging(ids: string[] | null): void;
  /** `slot` is the gap in the current order the rows were dropped into (0 = before the first). */
  drop(ids: string[], slot: number): void;
}

const THRESHOLD = 5; // pixels before a press becomes a drag
const EDGE = 36; // pixels from the top/bottom edge where the list auto-scrolls

export class ReorderDrag {
  private ids: string[] = [];
  private pointerId = -1;
  private startX = 0;
  private startY = 0;
  private lastY = 0;
  private active = false;
  private slot = 0;
  private timer: ReturnType<typeof setInterval> | undefined;

  constructor(
    private readonly scroller: HTMLElement,
    private readonly body: HTMLElement,
    private readonly line: HTMLElement,
    private readonly rowHeight: () => number,
    private readonly host: DragHost,
  ) {
    scroller.addEventListener("pointermove", (e) => this.move(e));
    scroller.addEventListener("pointerup", (e) => this.end(e, true));
    scroller.addEventListener("pointercancel", (e) => this.end(e, false));
    scroller.addEventListener("keydown", (e) => {
      if (e.key === "Escape" && this.pointerId >= 0) this.end(undefined, false);
    });
  }

  /** Call on pointerdown on the row handle of `id`. */
  press(e: PointerEvent, id: string): void {
    if (!this.host.enabled() || e.button !== 0) return;
    this.ids = this.host.idsFor(id);
    this.pointerId = e.pointerId;
    this.startX = e.clientX;
    this.startY = this.lastY = e.clientY;
    this.active = false;
  }

  private move(e: PointerEvent): void {
    if (e.pointerId !== this.pointerId) return;
    this.lastY = e.clientY;
    if (!this.active) {
      if (Math.hypot(e.clientX - this.startX, e.clientY - this.startY) < THRESHOLD) return;
      this.active = true;
      try {
        this.scroller.setPointerCapture(e.pointerId);
      } catch {
        // The pointer is already gone (e.g. a synthetic event); the drag still works while over the grid.
      }
      this.host.dragging(this.ids);
      this.timer = setInterval(() => this.autoScroll(), 16);
    }
    this.updateSlot();
  }

  /** Scrolls while the pointer rests near the top or bottom edge. */
  private autoScroll(): void {
    const rect = this.scroller.getBoundingClientRect();
    const top = rect.top + this.rowHeight(); // below the sticky header
    if (this.lastY < top + EDGE) this.scroller.scrollTop -= 12;
    else if (this.lastY > rect.bottom - EDGE) this.scroller.scrollTop += 12;
    else return;
    this.updateSlot();
  }

  private updateSlot(): void {
    const y = this.lastY - this.body.getBoundingClientRect().top;
    const n = this.host.order().length;
    const height = this.rowHeight();
    this.slot = Math.max(0, Math.min(n, Math.round(y / height)));
    this.line.style.top = `${this.slot * height}px`;
    this.line.hidden = false;
  }

  private end(e: PointerEvent | undefined, drop: boolean): void {
    if (e && e.pointerId !== this.pointerId) return;
    const wasActive = this.active;
    clearInterval(this.timer);
    this.pointerId = -1;
    this.active = false;
    this.line.hidden = true;
    if (!wasActive) return;
    this.host.dragging(null);
    if (drop) this.host.drop(this.ids, this.slot);
  }
}
