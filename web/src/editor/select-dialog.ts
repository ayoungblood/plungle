// "Select matching...": a form that builds a Selection (docs/selection.md), previews how many items
// match, and then selects them or shows only them. The page only builds and sends the JSON; the
// core evaluates it (R-FILT-01) and reports problems with the criteria as Q diagnostics.
import { el } from "../dom";
import type { Criterion, FieldInfo, FieldOption, ItemKind, Op, SelectResult, Selection } from "../editor-types";
import { plural } from "../format";

export type SelectAction = "select" | "add" | "only";

export interface SelectHost {
  kind: ItemKind;
  singular: string;
  fields: FieldInfo[];
  /** Number of items of the kind (for "greater than" on the position). */
  total: number;
  /** The bandplan's bands (channels only). */
  bands: string[];
  /** The items of a kind as choices (value = id). */
  options(kind: ItemKind): FieldOption[];
  /** Evaluates a selection in the core; undefined if the call failed (already reported). */
  select(selection: Selection): Promise<SelectResult | undefined>;
  /** How many of these ids the tab's current filter hides. */
  hiddenBy(ids: string[]): number;
  apply(ids: string[], action: SelectAction): void;
}

// ---- Fields and operators ------------------------------------------------------------------------

const OPS: Record<Op, { label: string; values: 0 | 1 | 2 }> = {
  is: { label: "is", values: 1 },
  is_not: { label: "is not", values: 1 },
  contains: { label: "contains", values: 1 },
  matches: { label: "matches (* and ?)", values: 1 },
  less: { label: "less than", values: 1 },
  greater: { label: "greater than", values: 1 },
  between: { label: "between", values: 2 },
  empty: { label: "is empty", values: 0 },
  not_empty: { label: "is not empty", values: 0 },
};

// The operators each kind of field allows (mirrors docs/selection.md; the core enforces it).
const TEXT_OPS: Op[] = ["is", "is_not", "contains", "matches", "empty", "not_empty"];
const NUMBER_OPS: Op[] = ["is", "is_not", "less", "greater", "between", "empty", "not_empty"];
const BOOL_OPS: Op[] = ["is", "is_not"];
const PICK_OPS: Op[] = ["is", "is_not"];

const YES_NO: FieldOption[] = [
  { value: "true", label: "Yes" },
  { value: "false", label: "No" },
];

/** What a criterion row can test: a field of the kind or one of the extra tests. */
interface Target {
  key: string;
  label: string;
  ops: Op[];
  /** Fixed values offered by `is` and `is not` (a drop-down instead of a text box). */
  choices?: FieldOption[];
  /** A blank choice is a real value (the "Any" of a group). */
  blankOk?: boolean;
  placeholder(op: Op): string;
  /** The criterion, or a message when the value cannot be used. Blank values are checked before. */
  build(op: Op, v: string, v2: string): Criterion | string;
}

const NUMBER_HINT: Partial<Record<FieldInfo["type"], string>> = {
  frequency: "MHz, e.g. 146.52",
  offset: "MHz, e.g. +0.6",
  power: "e.g. 5 W or 500 mW",
  timeout: "seconds",
  squelch: "0 to 100",
};

function fieldTarget(f: FieldInfo, options: (kind: ItemKind) => FieldOption[]): Target {
  const numeric = ["frequency", "offset", "power", "timeout", "squelch", "number"].includes(f.type) || (f.type === "derived" && f.key !== "zones");
  let choices: FieldOption[] | undefined;
  if (f.type === "enum") choices = f.options ?? [];
  else if (f.type === "bool") choices = YES_NO;
  else if (f.type === "reference" && f.reference) choices = options(f.reference);
  return {
    key: `f:${f.key}`,
    label: f.label,
    ops: f.type === "bool" ? BOOL_OPS : numeric ? NUMBER_OPS : TEXT_OPS,
    ...(choices ? { choices } : {}),
    placeholder: (op) => (op === "matches" ? "e.g. W0*" : (NUMBER_HINT[f.type] ?? "")),
    build: (op, v, v2) => ({ field: { field: f.key, op, ...(OPS[op].values >= 1 ? { value: v } : {}), ...(OPS[op].values === 2 ? { value2: v2 } : {}) } }),
  };
}

function positionTarget(total: number): Target {
  const whole = (text: string): number | null => (/^\d+$/.test(text) ? Number(text) : null);
  return {
    key: "position",
    label: "Position",
    ops: ["is", "less", "greater", "between"],
    placeholder: () => `1 to ${total}`,
    build: (op, v, v2) => {
      const a = whole(v);
      const b = whole(v2);
      if (a === null || (op === "between" && b === null)) return "A position is a whole number, counting from 1.";
      if (a < 1 || (b ?? a) < 1) return "Positions start at 1.";
      // No request: the core cannot take a range that ends before it starts.
      if (op === "less" && a === 1) return "No position is less than 1, so no item matches.";
      // Positions are 1-based and inclusive; the range ends at the last item (or at `a`, so "greater than" the last matches nothing).
      const range = (from: number, to: number): Criterion => ({ position: { from, to } });
      if (op === "less") return range(1, a - 1); // a >= 2 here
      if (op === "greater") return range(a + 1, Math.max(total, a + 1));
      return range(a, op === "between" ? (b ?? a) : a);
    },
  };
}

function bandTarget(bands: string[]): Target {
  return {
    key: "band",
    label: "Band",
    ops: PICK_OPS,
    choices: bands.map((b) => ({ value: b, label: b })),
    placeholder: () => "",
    build: (op, v) => (op === "is_not" ? { not: { band: v } } : { band: v }),
  };
}

function memberTarget(kind: ItemKind, label: string, any: string, options: (kind: ItemKind) => FieldOption[]): Target {
  return {
    key: `member:${kind}`,
    label,
    ops: PICK_OPS,
    choices: [{ value: "", label: any }, ...options(kind)],
    blankOk: true,
    placeholder: () => "",
    build: (op, v) => {
      const test: Criterion = { member_of: { kind, ...(v === "" ? {} : { id: v }) } };
      return op === "is_not" ? { not: test } : test;
    },
  };
}

function targetsFor(host: SelectHost): Target[] {
  const targets = host.fields.map((f) => fieldTarget(f, host.options));
  targets.push(positionTarget(host.total));
  if (host.kind === "channel") {
    targets.push(bandTarget(host.bands));
    targets.push(memberTarget("zone", "In zone", "Any zone", host.options));
    targets.push(memberTarget("scan_list", "In scan list", "Any scan list", host.options));
  }
  if (host.kind === "talkgroup") targets.push(memberTarget("talkgroup_list", "In talkgroup list", "Any talkgroup list", host.options));
  return targets;
}

// ---- State kept for the session ------------------------------------------------------------------

interface RowState {
  not: boolean;
  target: string;
  op: Op;
  value: string;
  value2: string;
}
interface DialogState {
  all: boolean;
  rows: RowState[];
}

/** The last form per kind, so reopening the dialog shows it again (not saved anywhere). */
const remembered = new Map<ItemKind, DialogState>();

let dialogCount = 0;

// ---- The dialog ----------------------------------------------------------------------------------

export function openSelectDialog(host: SelectHost): void {
  const uid = `select-dialog-${dialogCount++}`;
  const opener = document.activeElement as HTMLElement | null;
  const targets = targetsFor(host);
  const find = (key: string): Target => targets.find((t) => t.key === key) ?? targets[0]!;
  const firstRow = (): RowState => {
    const target = targets.find((t) => t.key === "f:name") ?? targets[0]!;
    return { not: false, target: target.key, op: target.ops.includes("contains") ? "contains" : target.ops[0]!, value: "", value2: "" };
  };
  const state: DialogState = remembered.get(host.kind) ?? { all: true, rows: [firstRow()] };
  remembered.set(host.kind, state);
  // A remembered row may name a field or choice that is gone.
  state.rows = state.rows.filter((r) => targets.some((t) => t.key === r.target));

  const rowsBox = el("div", { class: "sel-rows" });
  const matchSelect = el("select", { id: `${uid}-match`, class: "field-control" });
  matchSelect.append(el("option", { value: "all" }, "All of these criteria"), el("option", { value: "any" }, "Any of these criteria"));
  matchSelect.value = state.all ? "all" : "any";
  const addButton = el("button", { type: "button", class: "secondary" }, "Add criterion");
  const status = el("p", { class: "sel-status", role: "status", "aria-live": "polite" });
  const errors = el("ul", { class: "sel-errors" });
  const note = el("p", { class: "muted sel-note" });
  const selectButton = el("button", { type: "submit", class: "primary" }, "Select");
  const addToButton = el("button", { type: "button", class: "secondary" }, "Add to selection");
  const onlyButton = el("button", { type: "button", class: "secondary" }, "Show only these");
  const cancel = el("button", { type: "button", class: "secondary" }, "Cancel");
  const actions = [selectButton, addToButton, onlyButton];

  const titleId = `${uid}-title`;
  const form = el(
    "form",
    { method: "dialog" },
    el("h2", { id: titleId }, `Select matching ${host.singular}s`),
    el("p", { class: "muted" }, "Describe the items you want; the count updates as you type."),
    el("div", { class: "field sel-match" }, el("label", { for: matchSelect.id }, "Match"), matchSelect),
    rowsBox,
    el("div", { class: "button-row" }, addButton),
    status,
    errors,
    note,
    el("div", { class: "button-row" }, selectButton, addToButton, onlyButton, cancel),
  );
  const dialog = el("dialog", { class: "dialog sel-dialog", "aria-labelledby": titleId }, form);

  let result: SelectResult | null = null;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let seq = 0;
  let open = true;

  // ---- Rows ----

  const rowElements: HTMLElement[] = [];

  function renumber(): void {
    rowElements.forEach((row, i) => {
      row.setAttribute("aria-label", `Criterion ${i + 1}`);
      for (const control of row.querySelectorAll<HTMLElement>("[data-part]")) {
        control.setAttribute("aria-label", `Criterion ${i + 1} ${control.dataset["part"]}`);
      }
    });
  }

  function addRow(row: RowState): HTMLElement {
    const notBox = el("input", { type: "checkbox", "data-part": "not" });
    notBox.checked = row.not;
    notBox.addEventListener("change", () => {
      row.not = notBox.checked;
      changed();
    });
    const fieldSelect = el("select", { class: "field-control", "data-part": "field" });
    for (const t of targets) fieldSelect.append(el("option", { value: t.key }, t.label));
    fieldSelect.value = row.target;
    const opSelect = el("select", { class: "field-control", "data-part": "operator" });
    const valueBox = el("span", { class: "sel-values" });
    const remove = el("button", { type: "button", class: "secondary", "data-part": "remove" }, "Remove");
    const rowEl = el("div", { class: "sel-row", role: "group" }, el("label", { class: "check sel-not" }, notBox, "Not"), fieldSelect, opSelect, valueBox, remove);

    // A text box or a drop-down per value, depending on the field and operator.
    let valueKind = "";
    function fillValues(reset: boolean): void {
      const target = find(row.target);
      const spec = OPS[row.op];
      const useChoices = target.choices !== undefined && (row.op === "is" || row.op === "is_not");
      const kind = `${row.target}/${useChoices ? "pick" : "text"}/${spec.values}`;
      if (reset || kind !== valueKind) {
        // The first fill keeps a remembered value; later, a switch between drop-down and text box clears it.
        if (reset || (valueKind !== "" && valueKind.split("/")[1] !== kind.split("/")[1])) {
          row.value = "";
          row.value2 = "";
        }
        valueKind = kind;
        valueBox.replaceChildren();
        if (spec.values === 0) return;
        if (useChoices && target.choices) {
          const pick = el("select", { class: "field-control", "data-part": "value" });
          for (const c of target.choices) pick.append(el("option", { value: c.value }, c.label));
          if (!target.choices.some((c) => c.value === row.value)) row.value = target.choices[0]?.value ?? "";
          pick.value = row.value;
          pick.addEventListener("change", () => {
            row.value = pick.value;
            changed();
          });
          valueBox.append(pick);
        } else {
          const text = (part: string, get: () => string, set: (v: string) => void) => {
            const input = el("input", { type: "text", class: "field-control", "data-part": part, autocomplete: "off", spellcheck: "false", autocapitalize: "off", placeholder: target.placeholder(row.op) });
            input.value = get();
            input.addEventListener("input", () => {
              set(input.value);
              changed();
            });
            return input;
          };
          valueBox.append(text("value", () => row.value, (v) => (row.value = v)));
          if (spec.values === 2) valueBox.append(el("span", { class: "sel-and" }, "and"), text("upper value", () => row.value2, (v) => (row.value2 = v)));
        }
        renumber();
      }
    }
    function fillOps(): void {
      const target = find(row.target);
      opSelect.replaceChildren(...target.ops.map((op) => el("option", { value: op }, OPS[op].label)));
      if (!target.ops.includes(row.op)) row.op = target.ops[0]!;
      opSelect.value = row.op;
    }

    fieldSelect.addEventListener("change", () => {
      row.target = fieldSelect.value;
      fillOps();
      fillValues(true);
      changed();
    });
    opSelect.addEventListener("change", () => {
      row.op = opSelect.value as Op;
      fillValues(false);
      changed();
    });
    remove.addEventListener("click", () => {
      const i = rowElements.indexOf(rowEl);
      rowElements.splice(i, 1);
      state.rows.splice(i, 1);
      rowEl.remove();
      renumber();
      (rowElements[Math.min(i, rowElements.length - 1)]?.querySelector<HTMLElement>("select") ?? addButton).focus();
      changed();
    });

    fillOps();
    fillValues(false);
    rowElements.push(rowEl);
    rowsBox.append(rowEl);
    renumber();
    return rowEl;
  }

  // ---- Preview ----

  /** The selection the form describes, or why it is not complete yet. */
  function build(): Selection | string {
    if (state.rows.length === 0) return "Add a criterion.";
    const criteria: Criterion[] = [];
    for (const [i, row] of state.rows.entries()) {
      const target = find(row.target);
      const spec = OPS[row.op];
      const blank = (v: string) => v.trim() === "" && !target.blankOk;
      if ((spec.values >= 1 && blank(row.value)) || (spec.values === 2 && blank(row.value2))) return `Criterion ${i + 1} (${target.label}) needs a value.`;
      const built = target.build(row.op, row.value.trim(), row.value2.trim());
      if (typeof built === "string") return `Criterion ${i + 1} (${target.label}): ${built}`;
      criteria.push(row.not ? { not: built } : built);
    }
    return { kind: host.kind, match: state.all ? { all: criteria } : { any: criteria } };
  }

  function showStatus(text: string, problems: string[] = []): void {
    status.textContent = text;
    errors.replaceChildren(...problems.map((p) => el("li", {}, p)));
  }

  function changed(): void {
    state.all = matchSelect.value === "all";
    result = null;
    for (const b of actions) b.disabled = true;
    note.textContent = "";
    clearTimeout(timer);
    const selection = build();
    if (typeof selection === "string") {
      seq++;
      showStatus(selection);
      return;
    }
    showStatus("Checking...");
    timer = setTimeout(() => void preview(selection), 250);
  }

  async function preview(selection: Selection): Promise<void> {
    const mine = ++seq;
    const answer = await host.select(selection);
    if (mine !== seq || !open) return; // the form changed meanwhile
    if (!answer) {
      showStatus("The check failed; see the message at the top of the page.");
      return;
    }
    const problems = answer.diagnostics.filter((d) => d.severity === "error");
    if (problems.length > 0) {
      showStatus("These criteria cannot be used:", problems.map((d) => d.message));
      return;
    }
    result = answer;
    const n = answer.ids.length;
    showStatus(n === 0 ? `No ${host.singular}s match.` : `${plural(n, host.singular)} ${n === 1 ? "matches" : "match"}.`);
    for (const b of actions) b.disabled = n === 0;
    const hidden = host.hiddenBy(answer.ids);
    if (hidden > 0) {
      note.textContent = `${hidden} of these ${hidden === 1 ? "is" : "are"} hidden by the filter on this tab. Select and Add to selection clear that filter first; Show only these replaces it.`;
    }
  }

  // ---- Wiring ----

  const close = () => {
    open = false;
    clearTimeout(timer);
    dialog.close();
    dialog.remove();
    // The browser restores focus too, but the opener may be a grid cell that was recycled.
    if (opener?.isConnected) opener.focus();
  };
  const finish = (action: SelectAction) => {
    const ids = result?.ids;
    if (!ids || ids.length === 0) return;
    close();
    host.apply(ids, action);
  };
  cancel.addEventListener("click", close);
  dialog.addEventListener("cancel", (e) => {
    e.preventDefault(); // Escape: close through our own path so the focus is restored once
    close();
  });
  form.addEventListener("submit", (e) => {
    e.preventDefault(); // Enter in a text box = Select
    finish("select");
  });
  addToButton.addEventListener("click", () => finish("add"));
  onlyButton.addEventListener("click", () => finish("only"));
  matchSelect.addEventListener("change", changed);
  addButton.addEventListener("click", () => {
    const row = firstRow();
    state.rows.push(row);
    addRow(row).querySelector<HTMLElement>("select")?.focus();
    changed();
  });

  for (const row of state.rows) addRow(row);
  document.body.append(dialog);
  dialog.showModal();
  (rowsBox.querySelector<HTMLElement>("[data-part=value]") ?? rowsBox.querySelector<HTMLElement>("select") ?? addButton).focus();
  changed();
}
