// The item form: every field of one item in a panel beside the grid (a full-screen dialog at phone
// width). Each field is committed on its own through `set`, with the core's message shown under
// it. Fields that do not apply to the item's mode are hidden. This is the main editing path on a
// phone and with a screen reader, so it is a plain form: labelled controls, no custom widgets.
import { el, setChildren } from "../dom";
import type { FieldInfo, ItemKind, ViewRow } from "../editor-types";
import { createToneList } from "../grid/editors";
import type { Diagnostic } from "../types";
import { createControl, type FieldControl, type ReferenceOptions } from "./field-control";
import { KIND_LABEL } from "./kinds";

export interface ItemFormHost {
  getRow(id: string): ViewRow | undefined;
  referenceOptions: ReferenceOptions;
  /** Validation problems located at the item. */
  problems(id: string): Diagnostic[];
  /** Sets one field; resolves to the core's error message, or null on success. */
  set(id: string, field: string, value: string): Promise<string | null>;
  /** The id `delta` rows away in the current view, or null at the ends. */
  neighbor(id: string, delta: -1 | 1): string | null;
  /** The form closed: put the focus back where the user came from. */
  closed(id: string, opener: HTMLElement | null): void;
  /** Reports a failure that can no longer be shown beside its field. */
  setStatus(message: string): void;
}

interface FieldRow {
  field: FieldInfo;
  wrapper: HTMLElement;
  control: FieldControl | null;
  /** Shows the value of a derived field. */
  text: HTMLElement | null;
  error: HTMLElement;
}

const PHONE = "(max-width: 600px)";
let formCount = 0;

export class ItemForm {
  readonly element: HTMLDialogElement;
  private readonly uid = `item-form-${formCount++}`;
  private readonly rows: FieldRow[] = [];
  private readonly title = el("h3");
  private readonly previous = el("button", { type: "button", class: "secondary" }, "Previous");
  private readonly next = el("button", { type: "button", class: "secondary" }, "Next");
  private readonly saved = el("p", { class: "visually-hidden", role: "status", "aria-live": "polite" });
  private readonly problemList = el("div", { class: "item-problems" });
  private id: string | null = null;
  private opener: HTMLElement | null = null;

  constructor(
    private readonly kind: ItemKind,
    private readonly fields: FieldInfo[],
    private readonly host: ItemFormHost,
  ) {
    const form = el("div", { class: "item-fields" }, createToneList(`${this.uid}-tones`));
    for (const field of fields) {
      const row = this.buildField(field);
      this.rows.push(row);
      form.append(row.wrapper);
    }
    const close = el("button", { type: "button", class: "secondary" }, "Close");
    close.addEventListener("click", () => this.close());
    this.title.id = `${this.uid}-title`;
    this.title.tabIndex = -1; // focus target when no field is editable
    this.previous.addEventListener("click", () => this.step(-1));
    this.next.addEventListener("click", () => this.step(1));

    this.element = el(
      "dialog",
      { class: "item-panel", "aria-labelledby": this.title.id },
      el("div", { class: "item-head" }, this.title, el("div", { class: "button-row" }, this.previous, this.next, close)),
      form,
      this.problemList,
      this.saved,
    );
    this.element.addEventListener("keydown", (e) => {
      if (e.key === "Escape") {
        e.preventDefault();
        this.close();
      }
    });
    // A modal dialog also closes itself on Escape; route that through close() too.
    this.element.addEventListener("cancel", (e) => {
      e.preventDefault();
      this.close();
    });
  }

  get isOpen(): boolean {
    return this.id !== null;
  }

  get openId(): string | null {
    return this.id;
  }

  /** `opener` is the element to give the focus back to when the form closes. */
  open(id: string, opener: HTMLElement | null): void {
    const wasOpen = this.isOpen;
    if (this.id !== id) this.clearErrors();
    this.id = id;
    if (!wasOpen) {
      this.opener = opener;
      // Phone width: a modal dialog (focus kept inside, page behind inert). Wider: a side panel.
      if (window.matchMedia(PHONE).matches) this.element.showModal();
      else this.element.show();
    }
    this.refresh();
    // Focus the first field that is shown, so the form can be used straight away.
    const first = this.rows.find((r) => r.control && !r.wrapper.hidden);
    (first?.control?.element ?? this.title).focus();
  }

  /** Errors belong to the item they were shown for. */
  private clearErrors(): void {
    for (const { control, error } of this.rows) {
      error.hidden = true;
      control?.element.removeAttribute("aria-invalid");
    }
  }

  close(): void {
    const id = this.id;
    if (id === null) return;
    this.id = null;
    this.element.close();
    this.host.closed(id, this.opener);
    this.opener = null;
  }

  private step(delta: -1 | 1): void {
    const target = this.id === null ? null : this.host.neighbor(this.id, delta);
    if (target !== null) this.open(target, this.opener);
  }

  // ---- Building -----------------------------------------------------------------------------

  private buildField(field: FieldInfo): FieldRow {
    const error = el("div", { class: "field-error", role: "alert" });
    error.hidden = true;
    const wrapper = el("div", { class: "field" });
    if (field.type === "derived" || !field.editable) {
      const text = el("div", { class: "derived-value" });
      wrapper.append(el("span", { class: "field-label" }, field.label), text);
      return { field, wrapper, control: null, text, error };
    }
    const control = createControl(field, "", false, this.host.referenceOptions, `${this.uid}-tones`);
    const input = control.element;
    input.id = `${this.uid}-${field.key}`;
    input.setAttribute("aria-describedby", `${input.id}-help ${input.id}-error`);
    error.id = `${input.id}-error`;
    wrapper.append(el("label", { for: input.id }, field.label), input, el("div", { class: "muted field-hint", id: `${input.id}-help` }, field.help), error);
    input.addEventListener("change", () => void this.commit(field, control, error));
    return { field, wrapper, control, text: null, error };
  }

  // ---- Showing ------------------------------------------------------------------------------

  /** Redraws from the row: values, which fields apply, and the problems. */
  refresh(): void {
    const row = this.id === null ? undefined : this.host.getRow(this.id);
    if (!row) {
      this.close();
      return;
    }
    this.title.textContent = `${capitalize(KIND_LABEL[this.kind].singular)}: ${row.cells["name"] || row.id}`;
    for (const { field, wrapper, control, text, error } of this.rows) {
      wrapper.hidden = row.na.includes(field.key);
      if (text) text.textContent = row.cells[field.key] || "None";
      // Leave a field the user is typing in, or that shows an error for what they typed.
      if (control && error.hidden && !(control.element === document.activeElement && control.isChanged())) {
        control.set(row.values[field.key] ?? "");
      }
    }
    this.previous.disabled = this.host.neighbor(row.id, -1) === null;
    this.next.disabled = this.host.neighbor(row.id, 1) === null;
    this.refreshProblems();
  }

  /** The list of choices of reference fields changed (an item was added or deleted). */
  refreshChoices(): void {
    for (const { field, control } of this.rows) {
      if (control && field.reference) control.setChoices([{ value: "", label: "None" }, ...this.host.referenceOptions(field.reference)]);
    }
    this.refresh();
  }

  refreshProblems(): void {
    const diagnostics = this.id === null ? [] : this.host.problems(this.id);
    setChildren(
      this.problemList,
      diagnostics.length > 0 && el("h4", {}, "Problems with this item"),
      diagnostics.length > 0 &&
        el(
          "ul",
          {},
          ...diagnostics.map((d) => {
            const column = this.fields.find((f) => f.key === d.location?.field)?.label;
            return el("li", { class: `sev-${d.severity}` }, `${d.severity === "error" ? "Error" : d.severity === "warning" ? "Warning" : "Note"}: `, column && `${column}: `, d.message);
          }),
        ),
    );
  }

  // ---- Committing ---------------------------------------------------------------------------

  private async commit(field: FieldInfo, control: FieldControl, error: HTMLElement): Promise<void> {
    const id = this.id;
    if (id === null || !control.isChanged()) return;
    const message = await this.host.set(id, field.key, control.value());
    if (this.id !== id) {
      // The form shows another item now (Previous/Next, or closed): its controls are not ours to mark.
      if (message !== null) this.host.setStatus(`${field.label} of the previous item was not changed: ${message}`);
      return;
    }
    if (message === null) {
      control.markApplied();
      error.hidden = true;
      control.element.removeAttribute("aria-invalid");
      this.saved.textContent = `${field.label} saved.`;
    } else {
      error.textContent = message;
      error.hidden = false;
      control.element.setAttribute("aria-invalid", "true");
    }
  }
}

function capitalize(text: string): string {
  return text.charAt(0).toUpperCase() + text.slice(1);
}
