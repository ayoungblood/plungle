// The list of sources in the working copy: the codeplug it started as and each one merged in later
// (R-MERGE-03). Shown in the Load tab and in the Config tab; redraws itself when a different
// working copy is opened or a merge adds a source.
import { el, setChildren } from "../dom";
import { plural } from "../format";
import type { Counts } from "../types";
import { ALL_KINDS, COUNT_KEY, KIND_LABEL } from "./kinds";
import type { EditorStore, SourceRecord } from "./store";

/** "20 channels, 2 zones", or "empty". */
export function countsText(counts: Counts): string {
  const parts = ALL_KINDS.filter((k) => counts[COUNT_KEY[k]] > 0).map((k) => plural(counts[COUNT_KEY[k]], KIND_LABEL[k].singular));
  return parts.length > 0 ? parts.join(", ") : "empty";
}

export class SourceList {
  readonly element = el("div", { class: "source-list" });

  constructor(
    private readonly store: EditorStore,
    private readonly formatName: (id: string) => string,
  ) {
    store.subscribe((event) => {
      if (event.type === "open" || event.type === "close" || event.type === "sources") this.render();
    });
    this.render();
  }

  render(): void {
    const sources = this.store.isOpen ? this.store.source.sources : [];
    this.element.hidden = sources.length === 0;
    setChildren(
      this.element,
      el(
        "ul",
        { class: "sources" },
        ...sources.map((s) => this.entry(s)),
      ),
      sources.length > 1 && el("p", { class: "muted" }, "Undoing a merge takes its items out again but does not remove its entry from this list."),
    );
  }

  private entry(s: SourceRecord): HTMLElement {
    const read = s.format ? `Read as ${this.formatName(s.format)}: ` : "";
    return el(
      "li",
      {},
      el("strong", {}, s.name),
      el("span", { class: `badge source-role is-${s.role}` }, s.role === "merge" ? "Merged" : s.format ? "Loaded" : "New"),
      el("div", { class: "muted" }, `${read}${countsText(s.counts)}. ${new Date(s.at).toLocaleString()}`),
    );
  }
}
