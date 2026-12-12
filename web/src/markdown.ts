// Renders the driver instructions (a small Markdown subset) as DOM without innerHTML.
// Supported: paragraphs, "- " / "* " bullet lists, "1. " numbered lists, **bold**, *italic*,
// `code`, and [text](https://link). Anything else is shown as plain text.
import { el } from "./dom";

const INLINE = /(\*\*[^*]+\*\*|`[^`]+`|\*[^*\s][^*]*\*|\[[^\]]+\]\(https?:\/\/[^)\s]+\))/;

function inline(text: string): Node[] {
  return text.split(INLINE).map((part) => {
    if (part.startsWith("**") && part.endsWith("**") && part.length > 4) {
      return el("strong", {}, part.slice(2, -2));
    }
    if (part.startsWith("`") && part.endsWith("`") && part.length > 2) {
      return el("code", {}, part.slice(1, -1));
    }
    if (part.startsWith("*") && part.endsWith("*") && part.length > 2) {
      return el("em", {}, part.slice(1, -1));
    }
    const link = /^\[([^\]]+)\]\((https?:\/\/[^)\s]+)\)$/.exec(part);
    if (link?.[1] && link[2]) {
      return el("a", { href: link[2], rel: "noopener noreferrer", target: "_blank" }, link[1]);
    }
    return document.createTextNode(part);
  });
}

export function renderMarkdown(text: string): DocumentFragment {
  const out = document.createDocumentFragment();
  let paragraph: string[] = [];
  let list: HTMLOListElement | HTMLUListElement | null = null;

  const flushParagraph = () => {
    if (paragraph.length) out.append(el("p", {}, ...inline(paragraph.join(" "))));
    paragraph = [];
  };

  for (const raw of text.split(/\r?\n/)) {
    const line = raw.trim();
    const bullet = /^[-*]\s+(.*)$/.exec(line);
    const numbered = /^\d+[.)]\s+(.*)$/.exec(line);
    if (bullet || numbered) {
      flushParagraph();
      const wanted = bullet ? "ul" : "ol";
      if (!list || list.tagName.toLowerCase() !== wanted) {
        list = el(wanted);
        out.append(list);
      }
      list.append(el("li", {}, ...inline((bullet ?? numbered)?.[1] ?? "")));
    } else if (line === "") {
      flushParagraph();
      list = null;
    } else {
      list = null;
      paragraph.push(line);
    }
  }
  flushParagraph();
  return out;
}
