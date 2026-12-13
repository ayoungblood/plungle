// "Add to zone...", "Add to scan list...", "Add to talkgroup list...": a dialog that asks which
// group the selected items join (or a name for a new one). The caller sends the commands.
import { el } from "../dom";
import type { ItemKind, ViewRow } from "../editor-types";
import { plural } from "../format";
import { fieldBlock, openDialog } from "./dialogs";
import { KIND_LABEL } from "./kinds";

/** Either an existing group's id or the name of a group to create. */
export type GroupChoice = { existing: string } | { newName: string };

const NEW = "\u0000new";

export function openGroupPicker(
  groupKind: ItemKind,
  itemNoun: string,
  itemCount: number,
  groups: ViewRow[],
  submit: (choice: GroupChoice) => Promise<string | null>,
): void {
  const noun = KIND_LABEL[groupKind].singular;
  const select = el("select", { class: "field-control" });
  select.append(
    ...groups.map((g) => el("option", { value: g.id }, `${g.cells["name"] || g.id} (${plural(g.members?.length ?? 0, "member")})`)),
    el("option", { value: NEW }, `New ${noun}...`),
  );
  const name = el("input", { type: "text", class: "field-control", autocomplete: "off" });
  const nameBlock = fieldBlock(`Name of the new ${noun}`, name);
  const sync = () => (nameBlock.hidden = select.value !== NEW);
  select.addEventListener("change", sync);
  select.value = groups[0]?.id ?? NEW;
  sync();

  openDialog(
    {
      title: `Add ${plural(itemCount, itemNoun)} to a ${noun}`,
      intro: "Items already in the group are skipped. They are added at the end, in codeplug order.",
      body: el("div", { class: "form-fields" }, fieldBlock(`Add to`, select), nameBlock),
      submitLabel: "Add",
      onSubmit: () => submit(select.value === NEW ? { newName: name.value.trim() } : { existing: select.value }),
    },
    () => select,
  );
}
