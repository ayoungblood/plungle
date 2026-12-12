// Tiny DOM helpers. Everything is built with createElement/textContent: text that comes from
// files, diagnostics, or the wasm module is never parsed as HTML.

type Child = Node | string | null | undefined | false;

/** Creates an element: `el("p", { class: "note" }, "text", childNode)`. */
export function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  attrs: Record<string, string> = {},
  ...children: Child[]
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  for (const [name, value] of Object.entries(attrs)) node.setAttribute(name, value);
  for (const child of children) {
    if (child === null || child === undefined || child === false) continue;
    node.append(child);
  }
  return node;
}

/** Looks up an element that index.html is known to contain. */
export function byId<T extends HTMLElement = HTMLElement>(id: string): T {
  const node = document.getElementById(id);
  if (!node) throw new Error(`index.html has no element with id "${id}"`);
  return node as T;
}

/** Removes the children of `node` and adds `children`. */
export function setChildren(node: Element, ...children: Child[]): void {
  node.replaceChildren(...children.filter((c): c is Node | string => !!c));
}

/** Fills a <select> with options and keeps the selection if it is still present. */
export function setOptions(
  select: HTMLSelectElement,
  options: { value: string; label: string; disabled?: boolean }[],
): void {
  const previous = select.value;
  select.replaceChildren(
    ...options.map((o) => {
      const option = el("option", { value: o.value }, o.label);
      option.disabled = o.disabled ?? false;
      return option;
    }),
  );
  if (options.some((o) => o.value === previous)) select.value = previous;
}
