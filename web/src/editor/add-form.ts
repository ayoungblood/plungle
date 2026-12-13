// The Add dialog: asks for the values a new item cannot do without; the core fills in the rest
// (TX = RX, default power, and so on) and refuses a value it cannot parse, which is shown here.
import { el } from "../dom";
import type { FieldInfo, ItemKind } from "../editor-types";
import { fieldBlock, openDialog } from "./dialogs";
import { createControl, type FieldControl } from "./field-control";
import { KIND_LABEL } from "./kinds";

/** The fields asked for, per kind. Everything else gets the core's default. */
const REQUIRED: Record<ItemKind, string[]> = {
  channel: ["name", "mode", "rx_frequency"],
  zone: ["name"],
  scan_list: ["name"],
  talkgroup: ["name", "number"],
  talkgroup_list: ["name"],
  radio_id: ["name", "number"],
};

export interface AddFormHost {
  fields: FieldInfo[];
  /** Adds the item; resolves to an error message, or null when it was added. */
  add(values: Record<string, string>): Promise<string | null>;
  /** Runs after the dialog closed because the item was added. */
  afterClose(): void;
}

export function openAddForm(kind: ItemKind, host: AddFormHost): void {
  const controls: [string, FieldControl][] = [];
  const body = el("div", { class: "form-fields" });
  for (const key of REQUIRED[kind]) {
    const field = host.fields.find((f) => f.key === key);
    if (!field) continue;
    const initial = field.type === "enum" ? (field.options?.[0]?.value ?? "") : "";
    const control = createControl(field, initial, false, () => [], "");
    controls.push([key, control]);
    body.append(fieldBlock(field.label, control.element, field.help));
  }
  openDialog({
    title: `Add ${KIND_LABEL[kind].singular}`,
    intro: kind === "channel" ? "Other values start at their defaults; change them in the table or with Edit selected." : undefined,
    body,
    submitLabel: "Add",
    onSubmit: () => host.add(Object.fromEntries(controls.map(([key, c]) => [key, c.value()]))),
    afterClose: () => host.afterClose(),
  });
}
