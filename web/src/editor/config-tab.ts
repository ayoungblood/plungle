// The Config tab: Radio IDs (a grid) and read-only information about the codeplug: where it came
// from, the files and encodings, and a summary of the driver-specific data kept with it.
import { el, setChildren } from "../dom";
import { renderFiles } from "../file-table";
import { plural } from "../format";
import type { KindView } from "./kind-view";
import { SourceList } from "./sources";
import type { EditorStore } from "./store";

export interface ConfigHost {
  formatName(id: string): string;
  /** The working copy as plungle JSON (read from the worker), or undefined if that failed. */
  loadJson(): Promise<string | undefined>;
}

/** The parts of the plungle JSON the summary reads: "extras" maps a driver id to its values. */
interface WithExtras {
  extras?: Record<string, Record<string, string>>;
}
interface CodeplugExtras extends WithExtras {
  source?: string;
  channels?: WithExtras[];
  zones?: WithExtras[];
  scan_lists?: WithExtras[];
  talkgroups?: WithExtras[];
  talkgroup_lists?: WithExtras[];
  radio_ids?: WithExtras[];
}

const ITEM_LISTS: [keyof CodeplugExtras, string][] = [
  ["channels", "channel"],
  ["zones", "zone"],
  ["scan_lists", "scan list"],
  ["talkgroups", "talkgroup"],
  ["talkgroup_lists", "talkgroup list"],
  ["radio_ids", "radio ID"],
];

export class ConfigTab {
  readonly element: HTMLElement;
  private readonly info = el("div", { class: "config-info" });
  private readonly sources: SourceList;
  private readonly extrasOut = el("div", { role: "status", "aria-live": "polite" });

  constructor(
    private readonly store: EditorStore,
    private readonly host: ConfigHost,
    radioIds: KindView,
  ) {
    this.sources = new SourceList(store, (id) => host.formatName(id));
    this.element = el("div", { class: "config-tab" }, el("h3", {}, "Radio IDs"), radioIds.element, this.info);
    this.render();
  }

  /** Redraws the information section (after a different codeplug was opened). */
  render(): void {
    const { source } = this.store;
    const from = source.format ? this.host.formatName(source.format) : "";
    const how =
      source.origin === "files"
        ? `read from ${from} files`
        : source.origin === "restored"
          ? `restored from the copy saved in this browser${from ? `, originally read from ${from} files` : ""}`
          : "a new codeplug";
    const loadExtras = el("button", { type: "button" }, "Summarize driver-specific data");
    loadExtras.addEventListener("click", () => void this.summarizeExtras());
    setChildren(
      this.info,
      el("h3", {}, "Codeplug information"),
      el("p", {}, el("strong", {}, source.name), ` (${how})`),
      el("h4", {}, "Sources"),
      this.sources.element,
      source.files.length > 0 && el("h4", {}, "Files and text encodings"),
      source.files.length > 0 && this.filesTable(),
      el("h4", {}, "Driver-specific data"),
      el(
        "p",
        { class: "muted" },
        "Settings of the radio or CPS that plungle does not model are kept with the codeplug and written back when " +
          "you export to the same format. They are read-only here.",
      ),
      el("p", {}, loadExtras),
      this.extrasOut,
    );
    setChildren(this.extrasOut);
  }

  private filesTable(): HTMLElement {
    const holder = el("div");
    renderFiles(holder, this.store.source.files, this.store.source.encodings);
    return holder;
  }

  private async summarizeExtras(): Promise<void> {
    const text = await this.host.loadJson();
    if (text === undefined) return;
    let codeplug: CodeplugExtras;
    try {
      codeplug = JSON.parse(text) as CodeplugExtras;
    } catch {
      setChildren(this.extrasOut, el("p", {}, "The codeplug could not be read back to summarize it."));
      return;
    }
    const lines: string[] = [];
    for (const [driver, values] of Object.entries(codeplug.extras ?? {})) {
      lines.push(`Codeplug-wide settings for ${this.host.formatName(driver)}: ${plural(Object.keys(values).length, "value")}.`);
    }
    for (const [key, noun] of ITEM_LISTS) {
      const items = (codeplug[key] as WithExtras[] | undefined) ?? [];
      const withExtras = items.filter((i) => i.extras && Object.keys(i.extras).length > 0);
      if (withExtras.length === 0) continue;
      const columns = new Set(withExtras.flatMap((i) => Object.entries(i.extras ?? {}).flatMap(([d, v]) => Object.keys(v).map((k) => `${d}/${k}`))));
      lines.push(`${withExtras.length} of ${plural(items.length, noun)} carry driver-specific values (${plural(columns.size, "distinct column")}).`);
    }
    setChildren(
      this.extrasOut,
      lines.length === 0 ? el("p", {}, "No driver-specific data is kept with this codeplug.") : el("ul", {}, ...lines.map((l) => el("li", {}, l))),
    );
  }
}
