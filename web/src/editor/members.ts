// The member editor beside the Zones, Scan lists, and Talkgroup lists grids: the ordered members
// of one group with Move up / Move down / Remove, and a filterable checklist to add more. Every
// change is a `set_members` or `add_members` command; the list is redrawn from the store.
import { el, setChildren } from "../dom";
import type { ViewRow } from "../editor-types";
import { plural } from "../format";

export interface MembersHost {
  /** What the members are called, e.g. "channel". */
  memberNoun: string;
  /** The group being edited. */
  getGroup(id: string): ViewRow | undefined;
  /** A member item (a channel or talkgroup). */
  getMember(id: string): ViewRow | undefined;
  /** Every item that could be added, in codeplug order. */
  candidates(): ViewRow[];
  /** Replace the member list; resolves to the core's error message, or null on success. */
  setMembers(id: string, members: string[]): Promise<string | null>;
  addMembers(id: string, members: string[]): Promise<string | null>;
  setStatus(message: string): void;
}

/** More matches than this are not drawn; the user narrows the filter instead. */
const PICK_LIMIT = 200;

type Action = "up" | "down" | "remove";
let editorCount = 0;

export class MembersEditor {
  readonly element: HTMLElement;
  private readonly uid = `members-${editorCount++}`;
  private readonly heading = el("h3", { id: `${this.uid}-heading` });
  private readonly hint = el("p", { class: "muted" });
  private readonly list = el("ol", { class: "member-list", "aria-labelledby": `${this.uid}-heading` });
  private readonly live = el("p", { class: "visually-hidden", role: "status", "aria-live": "polite" });
  private readonly picker = el("details", { class: "member-add" });
  private readonly pickSummary = el("summary");
  private readonly pickFilter = el("input", { type: "search", id: `${this.uid}-filter`, autocomplete: "off" });
  private readonly pickList = el("ul", { class: "pick-list" });
  private readonly pickMore = el("p", { class: "muted" });
  private readonly addButton = el("button", { type: "button", class: "primary" });
  private readonly chosen = new Set<string>();
  private groupId: string | null = null;

  constructor(
    private readonly host: MembersHost,
    private readonly groupNoun: string,
  ) {
    this.pickSummary.textContent = `Add ${host.memberNoun}s...`;
    this.addButton.addEventListener("click", () => void this.addChosen());
    this.pickFilter.addEventListener("input", () => this.renderPicker());
    this.picker.append(
      this.pickSummary,
      el("div", { class: "field" }, el("label", { for: this.pickFilter.id }, `Find ${host.memberNoun}s to add`), this.pickFilter),
      this.pickList,
      this.pickMore,
      this.addButton,
    );
    this.element = el("section", { class: "members" }, this.heading, this.hint, this.list, this.picker, this.live);
    this.refresh();
  }

  /** Shows the members of group `id`, or a hint to select one. */
  show(id: string | null): void {
    if (id === this.groupId) return; // arrow keys in the grid call this often; nothing to redraw
    this.groupId = id;
    this.chosen.clear();
    this.pickFilter.value = "";
    this.picker.open = false;
    this.live.textContent = "";
    this.refresh();
  }

  /** Redraws from the store (the group or its members' names changed). */
  refresh(): void {
    const group = this.groupId === null ? undefined : this.host.getGroup(this.groupId);
    this.picker.hidden = !group;
    if (!group) {
      this.heading.textContent = "Members";
      this.hint.textContent = `Select a single ${this.groupNoun} in the table to edit its members.`;
      setChildren(this.list);
      return;
    }
    this.hint.textContent = "";
    const members = group.members ?? [];
    this.heading.textContent = `Members of "${group.cells["name"] ?? group.id}" (${members.length})`;
    setChildren(this.list, ...members.map((id, i) => this.memberItem(id, i, members.length)));
    if (members.length === 0) setChildren(this.list, el("li", { class: "muted" }, `No ${this.host.memberNoun}s yet.`));
    this.renderPicker();
  }

  // ---- The ordered list ---------------------------------------------------------------------

  private memberItem(id: string, index: number, count: number): HTMLElement {
    const row = this.host.getMember(id);
    const name = row?.cells["name"] || id;
    const button = (action: Action, text: string, disabled: boolean) => {
      const b = el("button", { type: "button", class: "secondary", "data-action": action, "aria-label": `${text} ${name}` }, action === "up" ? "Up" : action === "down" ? "Down" : "Remove");
      b.disabled = disabled;
      b.addEventListener("click", () => void this.change(index, action, name));
      return b;
    };
    const detail = row ? [row.cells["rx_frequency"], row.cells["mode"], row.cells["number"]].filter(Boolean).join(" ") : "";
    return el(
      "li",
      { "data-index": String(index) },
      // The <ol> markers are hidden by the flex layout, so the position is drawn explicitly.
      el("span", { class: "member-position" }, `${index + 1}.`),
      el("span", { class: "member-name" }, name, detail && el("span", { class: "muted" }, ` ${detail}`)),
      el("span", { class: "member-buttons" }, button("up", "Move up", index === 0), button("down", "Move down", index === count - 1), button("remove", "Remove", false)),
    );
  }

  private async change(index: number, action: Action, name: string): Promise<void> {
    const groupId = this.groupId;
    if (groupId === null) return;
    // The members as they are now, not as they were when the buttons were drawn.
    const next = [...(this.host.getGroup(groupId)?.members ?? [])];
    if (index >= next.length) return;
    let target = index; // where the focus goes afterwards
    if (action === "remove") {
      next.splice(index, 1);
    } else {
      target = action === "up" ? index - 1 : index + 1;
      if (target < 0 || target >= next.length) return;
      const moved = next.splice(index, 1)[0];
      if (moved === undefined) return;
      next.splice(target, 0, moved);
    }
    const error = await this.host.setMembers(groupId, next);
    if (error !== null) {
      this.host.setStatus(error);
      return;
    }
    this.live.textContent = action === "remove" ? `Removed ${name}. ${plural(next.length, this.host.memberNoun)} left.` : `Moved ${name} ${action} to position ${target + 1} of ${next.length}.`;
    this.focusAfter(action, target, next.length);
  }

  /** The list was redrawn: put the focus back on the button the user pressed (or its neighbour if it is now disabled). */
  private focusAfter(action: Action, index: number, count: number): void {
    const item = this.list.querySelector<HTMLElement>(`li[data-index="${Math.min(index, count - 1)}"]`);
    const buttons = [...(item?.querySelectorAll<HTMLButtonElement>("button") ?? [])];
    const wanted = buttons.find((b) => b.dataset["action"] === action && !b.disabled) ?? buttons.find((b) => !b.disabled);
    if (wanted) wanted.focus();
    else this.pickSummary.focus();
  }

  // ---- The picker ---------------------------------------------------------------------------

  private renderPicker(): void {
    const group = this.groupId === null ? undefined : this.host.getGroup(this.groupId);
    if (!group) return;
    const present = new Set(group.members ?? []);
    const needle = this.pickFilter.value.trim().toLowerCase();
    const matches = this.host
      .candidates()
      .filter((r) => !present.has(r.id) && (needle === "" || Object.values(r.cells).join(" ").toLowerCase().includes(needle)));
    setChildren(
      this.pickList,
      ...matches.slice(0, PICK_LIMIT).map((row) => {
        const box = el("input", { type: "checkbox" });
        box.checked = this.chosen.has(row.id);
        box.addEventListener("change", () => {
          if (box.checked) this.chosen.add(row.id);
          else this.chosen.delete(row.id);
          this.syncAddButton();
        });
        const detail = [row.cells["rx_frequency"], row.cells["mode"], row.cells["number"]].filter(Boolean).join(" ");
        return el("li", {}, el("label", { class: "check" }, box, el("span", {}, row.cells["name"] || row.id, detail && el("span", { class: "muted" }, ` ${detail}`))));
      }),
    );
    this.pickMore.textContent =
      matches.length > PICK_LIMIT
        ? `Showing the first ${PICK_LIMIT} of ${matches.length} matches. Type in the box to narrow the list.`
        : matches.length === 0
          ? `No ${this.host.memberNoun}s to add${needle ? " match" : ""}.`
          : "";
    this.syncAddButton();
  }

  private syncAddButton(): void {
    this.addButton.disabled = this.chosen.size === 0;
    this.addButton.textContent = this.chosen.size === 0 ? "Add checked" : `Add ${plural(this.chosen.size, this.host.memberNoun)}`;
  }

  private async addChosen(): Promise<void> {
    const groupId = this.groupId;
    if (groupId === null || this.chosen.size === 0) return;
    // Add in codeplug order, not in the order the boxes were ticked.
    const ids = this.host.candidates().filter((r) => this.chosen.has(r.id)).map((r) => r.id);
    const error = await this.host.addMembers(groupId, ids);
    if (error !== null) {
      this.host.setStatus(error);
      return;
    }
    this.live.textContent = `Added ${plural(ids.length, this.host.memberNoun)}.`;
    this.chosen.clear();
    this.renderPicker();
    this.pickFilter.focus();
  }
}
