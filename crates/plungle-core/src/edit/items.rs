//! What all item kinds have in common, so moving, reordering, duplicating, and removing are
//! written once instead of once per kind.

use std::collections::{HashMap, HashSet};

use crate::diagnostics::{Code, Diagnostic, Fatal, ItemKind};
use crate::model::{
    Channel, Codeplug, Id, IdAllocator, RadioId, ScanList, Talkgroup, TalkgroupList, Zone,
};

/// An item with an id and a name.
pub(crate) trait Item: Clone + PartialEq {
    fn id(&self) -> &Id;
    fn name(&self) -> &str;
    fn set_id(&mut self, id: Id);
    fn set_name(&mut self, name: String);
    /// Copies don't come from the file their original was read from.
    fn forget_provenance(&mut self);
}

impl Item for Channel {
    fn id(&self) -> &Id {
        &self.id
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn set_id(&mut self, id: Id) {
        self.id = id;
    }
    fn set_name(&mut self, name: String) {
        self.name = name;
    }
    fn forget_provenance(&mut self) {
        self.provenance = None;
    }
}

impl Item for Zone {
    fn id(&self) -> &Id {
        &self.id
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn set_id(&mut self, id: Id) {
        self.id = id;
    }
    fn set_name(&mut self, name: String) {
        self.name = name;
    }
    fn forget_provenance(&mut self) {
        self.provenance = None;
    }
}

impl Item for ScanList {
    fn id(&self) -> &Id {
        &self.id
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn set_id(&mut self, id: Id) {
        self.id = id;
    }
    fn set_name(&mut self, name: String) {
        self.name = name;
    }
    fn forget_provenance(&mut self) {
        self.provenance = None;
    }
}

impl Item for Talkgroup {
    fn id(&self) -> &Id {
        &self.id
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn set_id(&mut self, id: Id) {
        self.id = id;
    }
    fn set_name(&mut self, name: String) {
        self.name = name;
    }
    fn forget_provenance(&mut self) {
        self.provenance = None;
    }
}

impl Item for TalkgroupList {
    fn id(&self) -> &Id {
        &self.id
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn set_id(&mut self, id: Id) {
        self.id = id;
    }
    fn set_name(&mut self, name: String) {
        self.name = name;
    }
    fn forget_provenance(&mut self) {
        self.provenance = None;
    }
}

impl Item for RadioId {
    fn id(&self) -> &Id {
        &self.id
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn set_id(&mut self, id: Id) {
        self.id = id;
    }
    fn set_name(&mut self, name: String) {
        self.name = name;
    }
    fn forget_provenance(&mut self) {
        self.provenance = None;
    }
}

/// An ordered list of items of one kind, used without knowing the kind. Indexes passed in must
/// be sorted, unique, and in range (see [`resolve`]); out-of-range ones are ignored.
pub(crate) trait ItemList {
    fn count(&self) -> usize;
    fn ids(&self) -> Vec<&Id>;
    fn names(&self) -> Vec<&str>;
    /// Moves the items at `indices` (keeping their order) so the block starts at `to`
    /// (clamped to the last possible start).
    fn move_block(&mut self, indices: &[usize], to: usize);
    /// New order: position `i` gets the item that was at `order[i]`. `order` must be a
    /// permutation of `0..count()`.
    fn permute(&mut self, order: &[usize]);
    /// Inserts a copy after each item at `indices`, with a new id and a unique name
    /// ("Name 2"); returns `(original id, copy id)` pairs in list order.
    fn duplicate(&mut self, indices: &[usize], fallback_id: &str) -> Vec<(Id, Id)>;
    /// Removes the items; returns their ids and names.
    fn remove(&mut self, indices: &[usize]) -> Vec<(Id, String)>;
}

impl<T: Item> ItemList for Vec<T> {
    fn count(&self) -> usize {
        self.len()
    }

    fn ids(&self) -> Vec<&Id> {
        self.iter().map(Item::id).collect()
    }

    fn names(&self) -> Vec<&str> {
        self.iter().map(Item::name).collect()
    }

    fn move_block(&mut self, indices: &[usize], to: usize) {
        let mut block = Vec::new();
        let mut rest = Vec::new();
        for (i, item) in std::mem::take(self).into_iter().enumerate() {
            if indices.binary_search(&i).is_ok() {
                block.push(item);
            } else {
                rest.push(item);
            }
        }
        let tail = rest.split_off(to.min(rest.len()));
        rest.extend(block);
        rest.extend(tail);
        *self = rest;
    }

    fn permute(&mut self, order: &[usize]) {
        let mut old: Vec<Option<T>> = std::mem::take(self).into_iter().map(Some).collect();
        *self = order
            .iter()
            .filter_map(|&i| old.get_mut(i).and_then(Option::take))
            .collect();
    }

    fn duplicate(&mut self, indices: &[usize], fallback_id: &str) -> Vec<(Id, Id)> {
        let mut ids = IdAllocator::new();
        let mut names: HashSet<String> = HashSet::new();
        for item in self.iter() {
            ids.reserve(item.id());
            names.insert(item.name().to_string());
        }
        let mut pairs = Vec::new();
        let mut result = Vec::with_capacity(self.len() + indices.len());
        for (i, item) in std::mem::take(self).into_iter().enumerate() {
            if indices.binary_search(&i).is_ok() {
                let name = unique_name(&names, item.name());
                names.insert(name.clone());
                let id = ids.allocate(&name, fallback_id);
                let mut copy = item.clone();
                pairs.push((item.id().clone(), id.clone()));
                copy.set_name(name);
                copy.set_id(id);
                copy.forget_provenance();
                result.push(item);
                result.push(copy);
            } else {
                result.push(item);
            }
        }
        *self = result;
        pairs
    }

    fn remove(&mut self, indices: &[usize]) -> Vec<(Id, String)> {
        let mut removed = Vec::new();
        let mut kept = Vec::with_capacity(self.len());
        for (i, item) in std::mem::take(self).into_iter().enumerate() {
            if indices.binary_search(&i).is_ok() {
                removed.push((item.id().clone(), item.name().to_string()));
            } else {
                kept.push(item);
            }
        }
        *self = kept;
        removed
    }
}

/// "Name 2", or "Name 3" if that is taken too, and so on.
fn unique_name(taken: &HashSet<String>, base: &str) -> String {
    (2u32..)
        .map(|n| format!("{base} {n}"))
        .find(|candidate| !taken.contains(candidate))
        .unwrap_or_else(|| format!("{base} copy"))
}

/// The list of `kind`, or `None` for kinds the editor does not edit (bands).
pub(crate) fn list(codeplug: &Codeplug, kind: ItemKind) -> Option<&dyn ItemList> {
    Some(match kind {
        ItemKind::Channel => &codeplug.channels,
        ItemKind::Zone => &codeplug.zones,
        ItemKind::ScanList => &codeplug.scan_lists,
        ItemKind::Talkgroup => &codeplug.talkgroups,
        ItemKind::TalkgroupList => &codeplug.talkgroup_lists,
        ItemKind::RadioId => &codeplug.radio_ids,
        ItemKind::Band => return None,
    })
}

/// Like [`list`], with an error for bands.
pub(crate) fn list_mut(
    codeplug: &mut Codeplug,
    kind: ItemKind,
) -> Result<&mut dyn ItemList, Fatal> {
    match kind {
        ItemKind::Channel => Ok(&mut codeplug.channels),
        ItemKind::Zone => Ok(&mut codeplug.zones),
        ItemKind::ScanList => Ok(&mut codeplug.scan_lists),
        ItemKind::Talkgroup => Ok(&mut codeplug.talkgroups),
        ItemKind::TalkgroupList => Ok(&mut codeplug.talkgroup_lists),
        ItemKind::RadioId => Ok(&mut codeplug.radio_ids),
        ItemKind::Band => Err(not_editable(kind)),
    }
}

pub(crate) fn not_editable(kind: ItemKind) -> Fatal {
    Diagnostic::new(
        Code::UnknownTarget,
        format!("plungle cannot edit {}s.", kind.noun()),
    )
    .into()
}

/// "There is no channel with the id \"x\"."
pub(crate) fn unknown_id(kind: ItemKind, id: &Id) -> Fatal {
    Diagnostic::new(
        Code::UnknownTarget,
        format!("There is no {} with the id \"{id}\".", kind.noun()),
    )
    .help("The item may have been deleted already; refresh the list and try again.")
    .into()
}

/// Positions of `ids` in the list: sorted and without repeats. An id that is not in the list
/// is an error (nothing should be changed on a stale selection).
pub(crate) fn resolve(
    list: &dyn ItemList,
    kind: ItemKind,
    ids: &[Id],
) -> Result<Vec<usize>, Fatal> {
    let mut positions: HashMap<&Id, usize> = HashMap::new();
    for (i, id) in list.ids().into_iter().enumerate() {
        positions.entry(id).or_insert(i);
    }
    let mut indices = Vec::with_capacity(ids.len());
    for id in ids {
        indices.push(*positions.get(id).ok_or_else(|| unknown_id(kind, id))?);
    }
    indices.sort_unstable();
    indices.dedup();
    Ok(indices)
}

/// A readable list of names: `"A", "B" and 3 more`.
pub(crate) fn name_list(names: &[String]) -> String {
    const SHOWN: usize = 3;
    let quoted: Vec<String> = names
        .iter()
        .take(SHOWN)
        .map(|n| format!("\"{n}\""))
        .collect();
    match names.len().saturating_sub(SHOWN) {
        0 => match quoted.split_last() {
            Some((last, first)) if !first.is_empty() => format!("{} and {last}", first.join(", ")),
            _ => quoted.join(""),
        },
        more => format!("{} and {more} more", quoted.join(", ")),
    }
}
