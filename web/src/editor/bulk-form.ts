// The Edit selected dialog: every editable field of the selected items, showing the value they
// share or "(mixed)". Only the fields the user changes are sent, as one batch of `set`s (one
// undo step). The core skips items a field does not apply to (color code on FM channels) and
// reports them, which the notice bar shows afterwards. Name is left out: one name on many items
// would make duplicates.
import { el } from "../dom";
import type { FieldInfo, ViewRow } from "../editor-types";
import { createToneList } from "../grid/editors";
import { fieldBlock, openDialog } from "./dialogs";
import { createControl, type FieldControl, type ReferenceOptions } from "./field-control";

export interface BulkFormHost {
  referenceOptions: ReferenceOptions;
  /** Sets the fields on all selected items at once; resolves to the core's error (and the field it is about, if known), or null on success. */
  apply(changes: { field: string; value: string }[]): Promise<{ message: string; field?: string } | null>;
}

export function openBulkForm(title: string, fields: FieldInfo[], rows: ViewRow[], host: BulkFormHost): void {
  const toneListId = "bulk-tones";
  const body = el("div", { class: "form-fields two-columns" }, createToneList(toneListId));
  const entries: { field: FieldInfo; control: FieldControl }[] = [];

  for (const field of fields) {
    if (!field.editable || field.key === "name") continue;
    const applicable = rows.filter((r) => !r.na.includes(field.key));
    const values = new Set(applicable.map((r) => r.values[field.key] ?? ""));
    const mixed = values.size > 1;
    const control = createControl(field, mixed ? "" : ([...values][0] ?? ""), mixed, host.referenceOptions, toneListId);
    let hint = field.help;
    if (applicable.length === 0) {
      control.element.disabled = true;
      hint = "Does not apply to the selected items.";
    } else if (applicable.length < rows.length) {
      hint += ` Skipped for ${rows.length - applicable.length} of the ${rows.length} selected items it does not apply to.`;
    }
    entries.push({ field, control });
    body.append(fieldBlock(field.label, control.element, hint));
  }

  openDialog({
    title,
    intro: "Only the fields you change are applied. All changes are one undo step.",
    body,
    submitLabel: "Apply",
    onSubmit: async () => {
      const changed = entries.filter((e) => !e.control.element.disabled && e.control.isChanged());
      if (changed.length === 0) return "Change at least one field, or choose Cancel.";
      // `fields` is in column order, so Mode comes before the fields that depend on it.
      const error = await host.apply(changed.map(({ field, control }) => ({ field: field.key, value: control.value() })));
      if (error === null) return null;
      // The batch is all or nothing, so nothing was applied; mark the field the error is about.
      const culprit = changed.find((e) => e.field.key === error.field);
      if (!culprit) return error.message;
      const { element } = culprit.control;
      element.setAttribute("aria-invalid", "true");
      element.addEventListener("input", () => element.removeAttribute("aria-invalid"), { once: true });
      element.focus();
      return `${culprit.field.label}: ${error.message}`;
    },
  });
}
