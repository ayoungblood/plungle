// The "how to export from / import into your CPS" box shown in the Load and Export tabs.
import { el, setChildren } from "./dom";
import { renderMarkdown } from "./markdown";
import type { DriverInfo } from "./types";

export function showInstructions(container: HTMLElement, heading: string, info: DriverInfo | undefined, text: string | undefined): void {
  if (!info || !text) {
    container.hidden = true;
    return;
  }
  setChildren(container, el("h3", {}, heading), renderMarkdown(text));
  container.hidden = false;
}
