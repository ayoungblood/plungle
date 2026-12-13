// The set of selected row ids. It is keyed by id, not by position, so it survives re-renders,
// filtering, sorting, and reordering. The grid decides when to notify and redraw.

export class Selection {
  private readonly ids = new Set<string>();
  /** The row a Shift-click or Shift+Arrow range starts from. */
  anchor: string | null = null;

  get size(): number {
    return this.ids.size;
  }

  has(id: string): boolean {
    return this.ids.has(id);
  }

  toArray(): string[] {
    return [...this.ids];
  }

  /** Replaces the selection. */
  set(ids: Iterable<string>): void {
    this.ids.clear();
    for (const id of ids) this.ids.add(id);
  }

  add(ids: Iterable<string>): void {
    for (const id of ids) this.ids.add(id);
  }

  remove(ids: Iterable<string>): void {
    for (const id of ids) this.ids.delete(id);
  }

  toggle(id: string): void {
    if (!this.ids.delete(id)) this.ids.add(id);
  }
}

/** The ids from `a` to `b` inclusive, in order (either way round); empty if either is unknown. */
export function idRange(order: string[], a: string, b: string): string[] {
  const i = order.indexOf(a);
  const j = order.indexOf(b);
  if (i < 0 || j < 0) return [];
  return order.slice(Math.min(i, j), Math.max(i, j) + 1);
}
