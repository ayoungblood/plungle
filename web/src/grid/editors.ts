// Cell editors: a text input (with a tone list for tones) or a <select>. Bool fields have no
// editor; the grid toggles them directly. The grid owns the keyboard handling around the editor
// (Enter, Tab, Escape); this file only builds the control and reads its value.
import { el } from "../dom";
import type { FieldInfo, FieldOption } from "../editor-types";

export interface CellEditor {
  /** The control to put in the cell. */
  element: HTMLInputElement | HTMLSelectElement;
  /** The text to send to the core. */
  value(): string;
}

/** The standard 50 CTCSS tones; the core also accepts DCS codes such as D023N, typed by hand. */
const CTCSS = (
  "67.0 69.3 71.9 74.4 77.0 79.7 82.5 85.4 88.5 91.5 94.8 97.4 100.0 103.5 107.2 110.9 114.8 " +
  "118.8 123.0 127.3 131.8 136.5 141.3 146.2 151.4 156.7 159.8 162.2 165.5 167.9 171.3 173.8 " +
  "177.3 179.9 183.5 186.2 189.9 192.8 196.6 199.5 203.5 206.5 210.7 218.1 225.7 229.1 233.6 " +
  "241.8 250.3 254.1"
).split(" ");

/** The word for "no tone" in the suggestion list; it is sent to the core as "". */
const NO_TONE = "none";

/** A <datalist> for tone fields. Create it once per grid and give its id to `createEditor`. */
export function createToneList(id: string): HTMLDataListElement {
  const list = el("datalist", { id });
  list.append(...[NO_TONE, ...CTCSS].map((tone) => el("option", { value: tone })));
  return list;
}

/** Builds the editor for `field`. `typed` is the character that started the edit, if any (text fields only). */
export function createEditor(
  field: FieldInfo,
  initial: string,
  typed: string | undefined,
  referenceOptions: (kind: NonNullable<FieldInfo["reference"]>) => FieldOption[],
  toneListId: string,
): CellEditor {
  let options: FieldOption[] | undefined;
  if (field.type === "enum") options = field.options ?? [];
  else if (field.type === "reference" && field.reference) {
    options = referenceOptions(field.reference);
    // The caller's list may or may not include "None"; a reference can always be cleared.
    if (!options.some((o) => o.value === "")) options = [{ value: "", label: "None" }, ...options];
  }

  if (options) return selectEditor(options, initial);

  const input = el("input", {
    type: "text",
    autocomplete: "off",
    spellcheck: "false",
    autocapitalize: "off",
  });
  if (field.type === "tone") input.setAttribute("list", toneListId);
  // Typing to start an edit replaces the old value; Enter/F2/double-click edits it.
  input.value = typed ?? initial;
  const isTone = field.type === "tone";
  return {
    element: input,
    value: () => {
      const text = input.value.trim();
      return isTone && text.toLowerCase() === NO_TONE ? "" : text;
    },
  };
}

/** A key that opens the editor does not pick a value: the grid commits on blur only if the value differs. */
function selectEditor(options: FieldOption[], initial: string): CellEditor {
  const select = el("select");
  select.append(...options.map((o) => el("option", { value: o.value }, o.label)));
  select.value = initial;
  // A stored value that is not among the options leaves nothing selected; keep it rather than send "".
  return { element: select, value: () => (select.selectedIndex < 0 ? initial : select.value) };
}
