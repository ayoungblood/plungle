// The diagnostics panel: summary counts, severity/text filters, entries grouped by severity and
// then by item, each with its code linked to the documentation. Used for the import diagnostics
// (Load tab), the conversion report (Export tab), and the editor's Problems tab.
import { el, setChildren } from "./dom";
import { downloadText } from "./download";
import {
  SEVERITIES,
  docsLink,
  itemLabel,
  severityCounts,
  severityLabel,
  sourceLocation,
  toCsv,
  toText,
} from "./report";
import type { Diagnostic, Severity } from "./types";

export interface PanelOptions {
  /** First line of downloaded text reports, e.g. "plungle import report". */
  reportTitle: () => string;
  /** Base name for downloaded report files (without extension). */
  fileBase: () => string;
  /** If set, entries located at an item get a "Show" button (the editor's Problems tab uses it to jump to the item). */
  onShow?: (d: Diagnostic) => void;
}

let panelCount = 0;

/** Entries rendered per severity at first; "Show more" adds this many. Keeps 100k diagnostics usable. */
const PAGE = 200;

export class DiagnosticsPanel {
  readonly element: HTMLElement;
  private diags: Diagnostic[] = [];
  private enabled = new Set<Severity>(SEVERITIES);
  private query = "";
  /** How many entries of each severity are rendered (grows with "Show more"). */
  private limit: Record<Severity, number> = { error: PAGE, warning: PAGE, info: PAGE };
  private readonly summary = el("p", { class: "diag-summary" });
  private readonly list = el("div", { class: "diag-list" });
  private readonly shown = el("p", { class: "muted", role: "status", "aria-live": "polite" });
  private readonly controls = el("div", { class: "diag-controls" });
  private readonly downloads = el("div", { class: "button-row" });

  constructor(private readonly options: PanelOptions) {
    const id = `diag-${panelCount++}`;
    const search = el("input", {
      type: "search",
      id: `${id}-search`,
      autocomplete: "off",
      placeholder: "Code, message, file, or item",
    });
    // Debounced: searching tens of thousands of diagnostics on every keystroke is wasteful.
    let timer: ReturnType<typeof setTimeout> | undefined;
    search.addEventListener("input", () => {
      clearTimeout(timer);
      timer = setTimeout(() => {
        this.query = search.value.trim().toLowerCase();
        this.resetLimits();
        this.renderList();
      }, 150);
    });

    const severityBoxes = el("fieldset", { class: "severity-filter" }, el("legend", {}, "Show"));
    for (const severity of SEVERITIES) {
      const box = el("input", { type: "checkbox", id: `${id}-${severity}` });
      box.checked = true;
      box.addEventListener("change", () => {
        if (box.checked) this.enabled.add(severity);
        else this.enabled.delete(severity);
        this.resetLimits();
        this.renderList();
      });
      severityBoxes.append(
        el("label", { class: `check sev-${severity}` }, box, ` ${severityLabel(severity, 2)}`),
      );
    }

    this.controls.append(
      severityBoxes,
      el("div", { class: "field" }, el("label", { for: `${id}-search` }, "Search"), search),
    );

    const textButton = el("button", { type: "button" }, "Download report (text)");
    textButton.addEventListener("click", () =>
      downloadText(`${options.fileBase()}-report.txt`, toText(options.reportTitle(), this.diags)),
    );
    const csvButton = el("button", { type: "button" }, "Download report (CSV)");
    csvButton.addEventListener("click", () =>
      downloadText(`${options.fileBase()}-report.csv`, toCsv(this.diags), "text/csv"),
    );
    this.downloads.append(textButton, csvButton);

    this.element = el("div", { class: "diagnostics" }, this.summary, this.controls, this.shown, this.list, this.downloads);
    this.set([]);
  }

  /** Replaces the diagnostics shown (filters keep their settings). */
  set(diags: Diagnostic[]): void {
    this.diags = diags;
    this.resetLimits();
    const has = diags.length > 0;
    this.controls.hidden = !has;
    this.downloads.hidden = !has;
    const counts = severityCounts(diags);
    if (!has) {
      setChildren(this.summary, "No problems found.");
    } else {
      setChildren(
        this.summary,
        ...SEVERITIES.flatMap((s) => [
          el("span", { class: `badge sev-${s}` }, `${counts[s]} ${severityLabel(s, counts[s]).toLowerCase()}`),
          " ",
        ]),
      );
    }
    this.renderList();
  }

  private resetLimits(): void {
    this.limit = { error: PAGE, warning: PAGE, info: PAGE };
  }

  private matches(d: Diagnostic): boolean {
    if (!this.enabled.has(d.severity)) return false;
    if (!this.query) return true;
    const haystack = [
      d.code,
      d.message,
      d.help,
      sourceLocation(d),
      itemLabel(d),
      d.change?.before,
      d.change?.after,
    ]
      .join("\n")
      .toLowerCase();
    return haystack.includes(this.query);
  }

  private renderList(): void {
    const visible = this.diags.filter((d) => this.matches(d));
    this.shown.textContent =
      this.diags.length === 0 ? "" : `Showing ${visible.length} of ${this.diags.length}.`;

    const sections: Node[] = [];
    for (const severity of SEVERITIES) {
      const inSeverity = visible.filter((d) => d.severity === severity);
      if (inSeverity.length === 0) continue;
      const rendered = inSeverity.slice(0, this.limit[severity]);
      // Group by item, keeping first-seen order.
      const groups = new Map<string, Diagnostic[]>();
      for (const d of rendered) {
        const key = itemLabel(d);
        const group = groups.get(key);
        if (group) group.push(d);
        else groups.set(key, [d]);
      }
      const section = el(
        "section",
        { class: `diag-severity sev-${severity}` },
        el("h4", {}, `${severityLabel(severity, inSeverity.length)} (${inSeverity.length})`),
      );
      for (const [label, entries] of groups) {
        section.append(
          el("h5", {}, label),
          el("ul", {}, ...entries.map((d) => this.entry(d))),
        );
      }
      const remaining = inSeverity.length - rendered.length;
      if (remaining > 0) {
        const more = el(
          "button",
          { type: "button", class: "secondary" },
          `Show ${Math.min(PAGE, remaining)} more (${rendered.length} of ${inSeverity.length} shown)`,
        );
        more.addEventListener("click", () => {
          this.limit[severity] += PAGE;
          this.renderList();
        });
        section.append(more);
      }
      sections.push(section);
    }
    setChildren(this.list, ...sections);
  }

  private showButton(d: Diagnostic): HTMLElement | null {
    const { onShow } = this.options;
    if (!onShow || !d.location?.item || d.location.item.kind === "band") return null;
    const button = el("button", { type: "button", class: "secondary diag-show" }, "Show");
    button.setAttribute("aria-label", `Show ${itemLabel(d)}${d.location.field ? `, field ${d.location.field}` : ""}`);
    button.addEventListener("click", () => onShow(d));
    return button;
  }

  private entry(d: Diagnostic): HTMLElement {
    const where = sourceLocation(d);
    return el(
      "li",
      { class: "diag-entry" },
      el(
        "a",
        { class: "code", href: docsLink(d.code), target: "_blank", rel: "noopener noreferrer", title: `About ${d.code}` },
        d.code,
      ),
      " ",
      el("span", { class: "message" }, d.message),
      where && el("div", { class: "where" }, `Location: ${where}`),
      d.change &&
        el(
          "div",
          { class: "change" },
          "Change: ",
          el("code", {}, d.change.before),
          " → ",
          el("code", {}, d.change.after),
        ),
      d.help && el("div", { class: "help" }, `What to do: ${d.help}`),
      this.showButton(d),
    );
  }
}
