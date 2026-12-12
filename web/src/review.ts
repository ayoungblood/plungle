// Read-only tables of the imported codeplug.
import { el, setChildren } from "./dom";
import { formatKhz, formatMhz, formatPower, formatSize, formatTone, plural } from "./format";
import type { Channel, Codeplug } from "./types";

/** Rows rendered at first; the rest appear on request so huge codeplugs stay responsive. */
const PAGE = 250;

interface Column<T> {
  header: string;
  cell: (row: T, index: number) => string;
  /** Right-align (numbers). */
  numeric?: boolean;
}

function table<T>(caption: string, columns: Column<T>[], rows: T[]): HTMLElement {
  const body = el("tbody");
  let shown = 0;
  const more = el("button", { type: "button", class: "secondary" });

  const showMore = () => {
    for (const [i, row] of rows.slice(shown, shown + PAGE).entries()) {
      body.append(
        el(
          "tr",
          {},
          ...columns.map((c) =>
            el("td", c.numeric ? { class: "num" } : {}, c.cell(row, shown + i)),
          ),
        ),
      );
    }
    shown = Math.min(rows.length, shown + PAGE);
    more.hidden = shown >= rows.length;
    more.textContent = `Show ${Math.min(PAGE, rows.length - shown)} more (${shown} of ${rows.length} shown)`;
  };
  more.addEventListener("click", showMore);
  showMore();

  // A scrollable region must be focusable so keyboard users can scroll it.
  return el(
    "div",
    {},
    el(
      "div",
      { class: "table-wrap", role: "region", tabindex: "0", "aria-label": caption },
      el(
        "table",
        {},
        el("caption", { class: "visually-hidden" }, caption),
        el("thead", {}, el("tr", {}, ...columns.map((c) => el("th", { scope: "col" }, c.header)))),
        body,
      ),
    ),
    more,
  );
}

/** One collapsible section per kind of item. */
function section(title: string, count: number, open: boolean, content: () => HTMLElement): HTMLElement {
  const details = el("details", {}, el("summary", {}, `${title} (${count})`));
  details.open = open;
  if (count === 0) {
    details.append(el("p", { class: "muted" }, "None."));
    return details;
  }
  // Build the table only when first opened.
  let built = false;
  const build = () => {
    if (built) return;
    built = true;
    details.append(content());
  };
  if (open) build();
  details.addEventListener("toggle", () => details.open && build());
  return details;
}

function channelDetails(
  c: Channel,
  talkgroupNames: Map<string, string>,
  listNames: Map<string, string>,
): string {
  const parts: string[] = [];
  if (c.mode === "fm") {
    parts.push(formatKhz(c.bandwidth));
    if (c.rx_tone) parts.push(`RX tone ${formatTone(c.rx_tone)}`);
    if (c.tx_tone) parts.push(`TX tone ${formatTone(c.tx_tone)}`);
  } else if (c.mode === "dmr") {
    parts.push(`TS${c.timeslot}`, `CC${c.color_code}`);
    if (c.talkgroup) parts.push(`TG ${talkgroupNames.get(c.talkgroup) ?? c.talkgroup}`);
    if (c.talkgroup_list) parts.push(`RX list ${listNames.get(c.talkgroup_list) ?? c.talkgroup_list}`);
  }
  if (c.rx_only) parts.push("RX only");
  return parts.join(", ");
}

/** "2 channels: A, B" for the items a zone or list refers to, by id. */
function nameList(ids: string[], names: Map<string, string>, noun: string): string {
  if (ids.length === 0) return "";
  return `${plural(ids.length, noun)}: ${ids.map((id) => names.get(id) ?? `${id} (missing)`).join(", ")}`;
}

function byIdMap(items: { id: string; name: string }[]): Map<string, string> {
  return new Map(items.map((i) => [i.id, i.name]));
}

const CALL_TYPES = { group: "Group", private: "Private", all_call: "All call" } as const;

export function renderReview(container: HTMLElement, codeplug: Codeplug): void {
  const channelNames = byIdMap(codeplug.channels);
  const talkgroupNames = byIdMap(codeplug.talkgroups);
  const listNames = byIdMap(codeplug.talkgroup_lists);
  const index = <T>(_: T, i: number) => String(i + 1);

  setChildren(
    container,
    section("Channels", codeplug.channels.length, true, () =>
      table(
        "Channels",
        [
          { header: "#", cell: index, numeric: true },
          { header: "Name", cell: (c: Channel) => c.name },
          { header: "RX (MHz)", cell: (c: Channel) => formatMhz(c.rx_frequency), numeric: true },
          { header: "TX (MHz)", cell: (c: Channel) => formatMhz(c.tx_frequency), numeric: true },
          { header: "Mode", cell: (c: Channel) => c.mode.toUpperCase() },
          { header: "Power", cell: (c: Channel) => formatPower(c.power) },
          { header: "Details", cell: (c: Channel) => channelDetails(c, talkgroupNames, listNames) },
        ],
        codeplug.channels,
      ),
    ),
    section("Zones", codeplug.zones.length, false, () =>
      table(
        "Zones",
        [
          { header: "#", cell: index, numeric: true },
          { header: "Name", cell: (z) => z.name },
          { header: "Channels", cell: (z) => nameList(z.channels, channelNames, "channel") },
        ],
        codeplug.zones,
      ),
    ),
    section("Talkgroups", codeplug.talkgroups.length, false, () =>
      table(
        "Talkgroups",
        [
          { header: "#", cell: index, numeric: true },
          { header: "Name", cell: (t) => t.name },
          { header: "DMR ID", cell: (t) => String(t.number), numeric: true },
          { header: "Call type", cell: (t) => CALL_TYPES[t.call_type ?? "group"] },
          { header: "Alert", cell: (t) => (t.alert ? "Yes" : "No") },
        ],
        codeplug.talkgroups,
      ),
    ),
    section("Talkgroup lists", codeplug.talkgroup_lists.length, false, () =>
      table(
        "Talkgroup lists",
        [
          { header: "#", cell: index, numeric: true },
          { header: "Name", cell: (l) => l.name },
          { header: "Talkgroups", cell: (l) => nameList(l.talkgroups, talkgroupNames, "talkgroup") },
        ],
        codeplug.talkgroup_lists,
      ),
    ),
    section("Scan lists", codeplug.scan_lists.length, false, () =>
      table(
        "Scan lists",
        [
          { header: "#", cell: index, numeric: true },
          { header: "Name", cell: (s) => s.name },
          { header: "Channels", cell: (s) => nameList(s.channels, channelNames, "channel") },
        ],
        codeplug.scan_lists,
      ),
    ),
    section("Radio IDs", codeplug.radio_ids.length, false, () =>
      table(
        "Radio IDs",
        [
          { header: "#", cell: index, numeric: true },
          { header: "Name", cell: (r) => r.name },
          { header: "DMR ID", cell: (r) => String(r.number), numeric: true },
        ],
        codeplug.radio_ids,
      ),
    ),
  );
}

/** The files that were read, each with the text encoding it was read with (R-ENC-02). */
export function renderFiles(
  container: HTMLElement,
  files: { path: string; size: number }[],
  encodings: Map<string, string>,
): void {
  setChildren(
    container,
    table(
      "Files and their text encodings",
      [
        { header: "File", cell: (f) => f.path },
        { header: "Size", cell: (f) => formatSize(f.size), numeric: true },
        { header: "Text encoding", cell: (f) => encodings.get(f.path) ?? "not text, or not read" },
      ],
      files,
    ),
  );
}
