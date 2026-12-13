// The Problems tab: the live validation of the working copy in the diagnostics panel, with a
// "Show" button on every entry that is located at an item.
import { DiagnosticsPanel } from "../diagnostics-panel";
import { el } from "../dom";
import { safeFileName } from "../format";
import type { Diagnostic } from "../types";

export class ProblemsTab {
  readonly element: HTMLElement;
  private readonly panel: DiagnosticsPanel;
  private readonly checkedAgainst = el("p", { class: "muted" });

  constructor(options: { title: () => string; fileBase: () => string; onShow: (d: Diagnostic) => void }) {
    this.panel = new DiagnosticsPanel({
      reportTitle: options.title,
      fileBase: () => `${safeFileName(options.fileBase())}-problems`,
      onShow: options.onShow,
    });
    this.element = el("div", { class: "problems-tab" }, this.checkedAgainst, this.panel.element);
  }

  /** `checked` describes what the validation covered, e.g. "the bandplan and the Anytone limits". */
  set(diagnostics: Diagnostic[], checked: string): void {
    this.checkedAgainst.textContent = `Checked against ${checked}. This list updates after every change.`;
    this.panel.set(diagnostics);
  }
}
