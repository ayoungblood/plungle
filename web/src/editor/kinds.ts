// The kinds of item the editor shows, with their names and tabs.
import type { ItemKind } from "../editor-types";

/** The kinds shown as a grid in a tab of their own (radio IDs are in the Config tab). */
export const GRID_KINDS = ["channel", "zone", "scan_list", "talkgroup", "talkgroup_list"] as const satisfies readonly ItemKind[];

export const ALL_KINDS: ItemKind[] = [...GRID_KINDS, "radio_id"];

export const KIND_LABEL: Record<ItemKind, { singular: string; plural: string }> = {
  channel: { singular: "channel", plural: "Channels" },
  zone: { singular: "zone", plural: "Zones" },
  scan_list: { singular: "scan list", plural: "Scan lists" },
  talkgroup: { singular: "talkgroup", plural: "Talkgroups" },
  // "RX group list" is the CPS term.
  talkgroup_list: { singular: "talkgroup list", plural: "Talkgroup lists (RX groups)" },
  radio_id: { singular: "radio ID", plural: "Radio IDs" },
};

/** Key of a kind in `Counts`. */
export const COUNT_KEY = {
  channel: "channels",
  zone: "zones",
  scan_list: "scan_lists",
  talkgroup: "talkgroups",
  talkgroup_list: "talkgroup_lists",
  radio_id: "radio_ids",
} as const satisfies Record<ItemKind, string>;
