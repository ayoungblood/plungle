// A modal dialog on the native <dialog> element: the browser traps the focus, makes the rest of the
// page inert, and closes on Escape. The forms (Add, Edit selected, Add to zone, Move to position)
// put their fields in the body; the dialog adds the title, an error line, and Cancel / submit.
import { el } from "../dom";

export interface DialogOptions {
  title: string;
  /** Short text under the title. */
  intro?: string;
  body: HTMLElement;
  submitLabel: string;
  /** Runs when the form is submitted (Enter or the button). Resolve to an error message to keep the dialog open, or null to close it. */
  onSubmit: () => Promise<string | null>;
  /** Runs after a successful submit, once the dialog is closed and the focus is back (e.g. to focus a new row). */
  afterClose?: () => void;
}

let dialogCount = 0;

/** Shows the dialog and moves the focus into it (to `focus`, or the first field). Focus returns to where it was on close. */
export function openDialog(options: DialogOptions, focus?: () => HTMLElement | null): void {
  const titleId = `dialog-title-${dialogCount++}`;
  const opener = document.activeElement as HTMLElement | null;
  const error = el("p", { class: "dialog-error", role: "alert" });
  error.hidden = true;
  const submit = el("button", { type: "submit", class: "primary" }, options.submitLabel);
  const cancel = el("button", { type: "button", class: "secondary" }, "Cancel");
  const form = el(
    "form",
    { method: "dialog" },
    el("h2", { id: titleId }, options.title),
    options.intro && el("p", { class: "muted" }, options.intro),
    options.body,
    error,
    el("div", { class: "button-row" }, submit, cancel),
  );
  const dialog = el("dialog", { class: "dialog", "aria-labelledby": titleId }, form);

  const close = () => {
    dialog.close();
    dialog.remove();
    // The browser restores focus too, but the opener may be a grid cell that was recycled.
    if (opener?.isConnected) opener.focus();
  };
  cancel.addEventListener("click", close);
  dialog.addEventListener("cancel", (e) => {
    e.preventDefault(); // Escape: close through our own path so focus is restored once
    close();
  });
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    submit.disabled = true;
    error.hidden = true;
    const message = await options.onSubmit().catch(() => "plungle hit an internal error; see the message at the top of the page.");
    submit.disabled = false;
    if (message === null) {
      close();
      options.afterClose?.();
    } else {
      error.textContent = message;
      error.hidden = false;
    }
  });

  document.body.append(dialog);
  dialog.showModal();
  (focus?.() ?? dialog.querySelector<HTMLElement>("input, select, textarea") ?? submit).focus();
}

/** A labelled form field: the label, the control, and a line for help or an error. */
export function fieldBlock(label: string, control: HTMLElement, hint?: string): HTMLElement {
  const id = control.id || `fb-${dialogCount++}`;
  control.id = id;
  const labelEl = el("label", { for: id }, label);
  const note = hint ? el("div", { class: "muted field-hint", id: `${id}-hint` }, hint) : null;
  if (note) control.setAttribute("aria-describedby", note.id);
  return el("div", { class: "field" }, labelEl, control, note);
}
