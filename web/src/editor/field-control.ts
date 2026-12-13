// An input for one field, chosen by the field's type: a <select> for enums, bools, and references,
// a text box for everything else. Used by the Add, Edit selected, and item forms. The control only
// holds text; the core parses it (R-EDIT-02).
import { el } from "../dom";
import type { FieldInfo, FieldOption, ItemKind } from "../editor-types";

/** Value of the "(mixed)" option of a select; it is never sent to the core. */
const MIXED = "\u0000mixed";

export interface FieldControl {
  element: HTMLInputElement | HTMLSelectElement;
  /** The text to send to the core. */
  value(): string;
  /** True if the user changed the control since it was set or last marked applied. */
  isChanged(): boolean;
  /** Shows `text` (or "(mixed)") and takes it as the unchanged state. */
  set(text: string, mixed?: boolean): void;
  /** The current value was accepted by the core: it is now the unchanged state. */
  markApplied(): void;
  /** Replaces the choices of a reference field, keeping the selection. */
  setChoices(options: FieldOption[]): void;
}

export type ReferenceOptions = (kind: ItemKind) => FieldOption[];

/** Fixed choices of a field; references list the items of the referred kind (plus "None"). */
function choicesFor(field: FieldInfo, referenceOptions: ReferenceOptions): FieldOption[] | null {
  if (field.type === "enum") return field.options ?? [];
  if (field.type === "bool") {
    return [
      { value: "true", label: "Yes" },
      { value: "false", label: "No" },
    ];
  }
  if (field.type === "reference" && field.reference) {
    return [{ value: "", label: "None" }, ...referenceOptions(field.reference).filter((o) => o.value !== "")];
  }
  return null;
}

export function createControl(
  field: FieldInfo,
  initial: string,
  mixed: boolean,
  referenceOptions: ReferenceOptions,
  toneListId: string,
): FieldControl {
  const choices = choicesFor(field, referenceOptions);
  return choices ? selectControl(choices, initial, mixed) : textControl(field, initial, mixed, toneListId);
}

function selectControl(choices: FieldOption[], initial: string, mixed: boolean): FieldControl {
  const select = el("select", { class: "field-control" });
  let baseline = "";
  let hasMixed = mixed;
  let currentChoices = choices;

  const fill = (options: FieldOption[], selected: string) => {
    select.replaceChildren(
      ...[...(hasMixed ? [{ value: MIXED, label: "(mixed)" }] : []), ...options].map((o) => el("option", { value: o.value }, o.label)),
    );
    select.value = selected;
  };
  const set = (text: string, isMixed = false) => {
    const refill = isMixed !== hasMixed; // rebuilding the options would close an open drop-down
    hasMixed = isMixed;
    baseline = isMixed ? MIXED : text;
    if (refill || select.options.length === 0) fill(currentChoices, baseline);
    else select.value = baseline;
  };
  set(initial, mixed);

  return {
    element: select,
    value: () => select.value,
    isChanged: () => select.value !== baseline,
    set,
    markApplied: () => {
      baseline = select.value;
    },
    setChoices: (options) => {
      currentChoices = options;
      fill(options, select.value);
    },
  };
}

/** The word for "no tone" in the suggestion list; it is sent to the core as "". */
const NO_TONE = "none";

function textControl(field: FieldInfo, initial: string, mixed: boolean, toneListId: string): FieldControl {
  const input = el("input", { type: "text", class: "field-control", autocomplete: "off", spellcheck: "false", autocapitalize: "off" });
  if (field.type === "tone") input.setAttribute("list", toneListId);
  if (field.type === "number") input.setAttribute("inputmode", "numeric");
  let baseline = "";
  const set = (text: string, isMixed = false) => {
    baseline = isMixed ? "" : text;
    input.value = baseline;
    input.placeholder = isMixed ? "(mixed)" : "";
  };
  set(initial, mixed);

  return {
    element: input,
    value: () => {
      const text = input.value.trim();
      return field.type === "tone" && text.toLowerCase() === NO_TONE ? "" : text;
    },
    isChanged: () => input.value !== baseline,
    set,
    markApplied: () => {
      baseline = input.value;
    },
    setChoices: () => {},
  };
}
