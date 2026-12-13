//! View rows: what the grid shows for each item, formatted by the core, and the difference
//! between two sets of rows ([`ViewDelta`]).
//!
//! The delta is generic: every kind's rows are recomputed and compared with the rows sent last
//! time, so derived cells (a channel's zones, a talkgroup's "used by") are right after any edit,
//! undo, or redo without per-command bookkeeping.

use std::collections::{BTreeMap, HashMap};
use std::ops::Index;

use serde::ser::{Serialize, SerializeMap, Serializer};

use super::access;
use super::fields::{FieldInfo, FieldType, field_infos};
use super::value::FieldValue;
use crate::diagnostics::ItemKind;
use crate::model::{Codeplug, Counts, Id, Mode};

/// The kinds the editor shows, in display order.
pub(crate) const KINDS: [ItemKind; 6] = [
    ItemKind::Channel,
    ItemKind::Zone,
    ItemKind::ScanList,
    ItemKind::Talkgroup,
    ItemKind::TalkgroupList,
    ItemKind::RadioId,
];

/// One item as the grid shows it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ViewRow {
    pub id: Id,
    /// Position in the list when the row was made. It is not part of what [`ViewDelta`]
    /// compares (a delete would change every later row), so use `order` to place rows.
    pub index: usize,
    /// Display text by field key; blank for fields that do not apply.
    pub cells: FieldMap,
    /// Text for editing by field key: what `Set` accepts, and the id for references.
    pub values: FieldMap,
    /// Keys of the fields that do not apply to this item (not editable).
    pub na: Vec<&'static str>,
    /// Member ids in order (zones, scan lists, talkgroup lists only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub members: Option<Vec<Id>>,
}

/// Text by field key, in column order. Serializes as a JSON object. (A `Vec` of pairs is much
/// cheaper to build than a map, and a 4000-channel grid builds 200,000 of these per edit.)
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FieldMap(Vec<(&'static str, String)>);

impl FieldMap {
    fn with_capacity(n: usize) -> Self {
        FieldMap(Vec::with_capacity(n))
    }

    fn push(&mut self, key: &'static str, text: String) {
        self.0.push((key, text));
    }

    pub fn get(&self, key: &str) -> Option<&String> {
        self.0.iter().find(|(k, _)| *k == key).map(|(_, v)| v)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&'static str, &String)> {
        self.0.iter().map(|(k, v)| (*k, v))
    }
}

impl Index<&str> for FieldMap {
    type Output = String;

    /// The text of a field, empty for an unknown key (a convenience, mostly for tests).
    fn index(&self, key: &str) -> &String {
        static EMPTY: String = String::new();
        self.get(key).unwrap_or(&EMPTY)
    }
}

impl Serialize for FieldMap {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (key, text) in &self.0 {
            map.serialize_entry(key, text)?;
        }
        map.end()
    }
}

impl ViewRow {
    /// Same content, ignoring `index`.
    fn same_content(&self, other: &ViewRow) -> bool {
        self.cells == other.cells
            && self.values == other.values
            && self.na == other.na
            && self.members == other.members
    }
}

/// Lookups shared by all rows: names for references and the calculated columns, built once per
/// rows call so each row is O(fields).
pub(crate) struct Context<'a> {
    names: HashMap<(ItemKind, &'a Id), &'a str>,
    zones_of: HashMap<&'a Id, Vec<&'a str>>,
    /// How many items refer to each talkgroup, scan list, and talkgroup list.
    uses: HashMap<(ItemKind, &'a Id), usize>,
}

impl<'a> Context<'a> {
    pub fn new(cp: &'a Codeplug) -> Self {
        let mut names = HashMap::new();
        for c in &cp.channels {
            names.insert((ItemKind::Channel, &c.id), c.name.as_str());
        }
        for s in &cp.scan_lists {
            names.insert((ItemKind::ScanList, &s.id), s.name.as_str());
        }
        for t in &cp.talkgroups {
            names.insert((ItemKind::Talkgroup, &t.id), t.name.as_str());
        }
        for l in &cp.talkgroup_lists {
            names.insert((ItemKind::TalkgroupList, &l.id), l.name.as_str());
        }
        for r in &cp.radio_ids {
            names.insert((ItemKind::RadioId, &r.id), r.name.as_str());
        }
        let mut zones_of: HashMap<&Id, Vec<&str>> = HashMap::new();
        for z in &cp.zones {
            for c in &z.channels {
                zones_of.entry(c).or_default().push(z.name.as_str());
            }
        }
        let mut uses: HashMap<(ItemKind, &Id), usize> = HashMap::new();
        for c in &cp.channels {
            if let Mode::Dmr(dmr) = &c.mode {
                if let Some(t) = &dmr.talkgroup {
                    *uses.entry((ItemKind::Talkgroup, t)).or_default() += 1;
                }
                if let Some(l) = &dmr.talkgroup_list {
                    *uses.entry((ItemKind::TalkgroupList, l)).or_default() += 1;
                }
            }
            if let Some(s) = &c.scan.scan_list {
                *uses.entry((ItemKind::ScanList, s)).or_default() += 1;
            }
        }
        for l in &cp.talkgroup_lists {
            for t in &l.talkgroups {
                *uses.entry((ItemKind::Talkgroup, t)).or_default() += 1;
            }
        }
        Context {
            names,
            zones_of,
            uses,
        }
    }

    pub fn name(&self, kind: ItemKind, id: &Id) -> Option<&str> {
        self.names.get(&(kind, id)).copied()
    }

    /// Zone names, comma-separated.
    pub fn zones_of(&self, channel: &Id) -> String {
        self.zones_of
            .get(channel)
            .map(|names| names.join(", "))
            .unwrap_or_default()
    }

    /// The number of channels (and, for talkgroups, receive group lists) referring to the item.
    pub fn uses(&self, kind: ItemKind, id: &Id) -> usize {
        self.uses.get(&(kind, id)).copied().unwrap_or(0)
    }
}

/// The typed value of every field of the item at `index` in `kind`'s list (`None`: not
/// applicable), for rows and for sorting.
pub(crate) fn item_values(
    cp: &Codeplug,
    ctx: &Context,
    kind: ItemKind,
) -> Vec<(Id, Vec<Option<FieldValue>>)> {
    let infos = field_infos(kind);
    let all = |get: &dyn Fn(&FieldInfo) -> Option<FieldValue>| infos.iter().map(get).collect();
    match kind {
        ItemKind::Channel => cp
            .channels
            .iter()
            .map(|c| (c.id.clone(), all(&|i| access::channel_value(c, i, ctx))))
            .collect(),
        ItemKind::Zone => cp
            .zones
            .iter()
            .map(|z| {
                (
                    z.id.clone(),
                    // Zones have no "used by" column.
                    all(&|i| access::list_value(z, z.channels.len(), 0, i)),
                )
            })
            .collect(),
        ItemKind::ScanList => cp
            .scan_lists
            .iter()
            .map(|s| {
                (
                    s.id.clone(),
                    all(&|i| {
                        let uses = ctx.uses(ItemKind::ScanList, &s.id);
                        access::list_value(s, s.channels.len(), uses, i)
                    }),
                )
            })
            .collect(),
        ItemKind::Talkgroup => cp
            .talkgroups
            .iter()
            .map(|t| (t.id.clone(), all(&|i| access::talkgroup_value(t, i, ctx))))
            .collect(),
        ItemKind::TalkgroupList => cp
            .talkgroup_lists
            .iter()
            .map(|l| {
                (
                    l.id.clone(),
                    all(&|i| {
                        let uses = ctx.uses(ItemKind::TalkgroupList, &l.id);
                        access::list_value(l, l.talkgroups.len(), uses, i)
                    }),
                )
            })
            .collect(),
        ItemKind::RadioId => cp
            .radio_ids
            .iter()
            .map(|r| (r.id.clone(), all(&|i| access::radio_id_value(r, i))))
            .collect(),
        ItemKind::Band => Vec::new(),
    }
}

/// Member ids of every zone, scan list, or talkgroup list, in list order.
fn members_of(cp: &Codeplug, kind: ItemKind) -> Vec<Option<Vec<Id>>> {
    match kind {
        ItemKind::Zone => cp.zones.iter().map(|z| Some(z.channels.clone())).collect(),
        ItemKind::ScanList => cp
            .scan_lists
            .iter()
            .map(|s| Some(s.channels.clone()))
            .collect(),
        ItemKind::TalkgroupList => cp
            .talkgroup_lists
            .iter()
            .map(|l| Some(l.talkgroups.clone()))
            .collect(),
        _ => Vec::new(),
    }
}

/// All rows of `kind`, in codeplug order.
pub(crate) fn build_rows(cp: &Codeplug, ctx: &Context, kind: ItemKind) -> Vec<ViewRow> {
    let infos = field_infos(kind);
    let mut members = members_of(cp, kind).into_iter();
    item_values(cp, ctx, kind)
        .into_iter()
        .enumerate()
        .map(|(index, (id, values))| {
            let mut row = ViewRow {
                id,
                index,
                cells: FieldMap::with_capacity(infos.len()),
                values: FieldMap::with_capacity(infos.len()),
                na: Vec::new(),
                members: members.next().flatten(),
            };
            for (info, value) in infos.iter().zip(values) {
                match value {
                    Some(value) => {
                        let (cell, text) = value.format(info, ctx);
                        row.cells.push(info.key, cell);
                        row.values.push(info.key, text);
                    }
                    None => {
                        row.cells.push(info.key, String::new());
                        row.values.push(info.key, String::new());
                        // Derived fields always apply; a missing one means a bug, not "n/a".
                        if info.field_type != FieldType::Derived {
                            row.na.push(info.key);
                        }
                    }
                }
            }
            row
        })
        .collect()
}

// --- delta -------------------------------------------------------------------------------------

/// Changes to one kind's rows since the last delta.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct KindDelta {
    /// New or changed rows.
    pub rows: Vec<ViewRow>,
    pub removed: Vec<Id>,
    /// The ids in order, present when the order changed (add, delete, move).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order: Option<Vec<Id>>,
}

/// What changed in the view since the previous [`super::Session::view_delta`] call.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ViewDelta {
    /// Only kinds with changes.
    pub kinds: BTreeMap<ItemKind, KindDelta>,
    pub counts: Counts,
}

/// The rows last sent for one kind.
#[derive(Debug, Default)]
pub(crate) struct SentRows {
    order: Vec<Id>,
    rows: HashMap<Id, ViewRow>,
}

/// Compares `new_rows` with what was `sent` before, returns the difference (if any), and
/// remembers `new_rows` as sent.
pub(crate) fn diff_rows(sent: &mut SentRows, new_rows: Vec<ViewRow>) -> Option<KindDelta> {
    let changed: Vec<ViewRow> = new_rows
        .iter()
        .filter(|row| {
            !sent
                .rows
                .get(&row.id)
                .is_some_and(|old| old.same_content(row))
        })
        .cloned()
        .collect();
    let new_order: Vec<Id> = new_rows.iter().map(|r| r.id.clone()).collect();
    let new_map: HashMap<Id, ViewRow> = new_rows.into_iter().map(|r| (r.id.clone(), r)).collect();
    let removed: Vec<Id> = sent
        .order
        .iter()
        .filter(|id| !new_map.contains_key(*id))
        .cloned()
        .collect();
    let order_changed = new_order != sent.order;
    sent.rows = new_map;
    sent.order = new_order;
    if changed.is_empty() && removed.is_empty() && !order_changed {
        return None;
    }
    Some(KindDelta {
        rows: changed,
        removed,
        order: order_changed.then(|| sent.order.clone()),
    })
}
