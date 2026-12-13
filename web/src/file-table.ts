// A table of the files that were read, each with the text encoding it was read with (R-ENC-02).
import { el, setChildren } from "./dom";
import { formatSize } from "./format";

/** Rows rendered at first; the rest appear on request so huge file lists stay responsive. */
const PAGE = 250;

interface Column<T> {
  header: string;
  cell: (row: T) => string;
  /** Right-align (numbers). */
  numeric?: boolean;
}

function table<T>(caption: string, columns: Column<T>[], rows: T[]): HTMLElement {
  const body = el("tbody");
  let shown = 0;
  const more = el("button", { type: "button", class: "secondary" });

  const showMore = () => {
    for (const row of rows.slice(shown, shown + PAGE)) {
      body.append(el("tr", {}, ...columns.map((c) => el("td", c.numeric ? { class: "num" } : {}, c.cell(row)))));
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
