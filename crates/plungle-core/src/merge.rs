//! Merging codeplugs (REQUIREMENTS R-MERGE-01..03).
//!
//! The items of an incoming codeplug are added after those of the base, kind by kind. An
//! incoming item whose kind and name match an item already in the result is a *conflict*:
//! identical items are merged silently (an info), otherwise a [`Resolution`] decides. Ids that
//! collide are re-allocated and every reference is rewritten, so the result always has unique ids
//! and only references that resolve.
//!
//! How it works, in three steps (see [`Engine`]):
//! 1. Every incoming item gets its final id up front: its own if free, else a new one. From then
//!    on incoming and base items can't be confused, and the incoming codeplug's references are
//!    rewritten to these ids.
//! 2. Items are decided kind by kind, in the order of what they refer to (radio IDs, talkgroups,
//!    talkgroup lists, channels, scan lists, zones). An incoming item that is dropped or
//!    replaces an existing one is recorded in `redirect`: references to it must point at the
//!    existing item instead.
//! 3. The references in everything that came from the incoming codeplug are redirected.
//!
//! Channels and scan lists refer to each other, so a channel's scan list is compared by name when
//! deciding whether two channels are identical (the scan lists are not decided yet then).

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::diagnostics::{Code, Diagnostic, Diagnostics, ItemKind, Outcome};
use crate::edit::{
    Context, FieldInfo, FieldType, FieldValue, Item, channel_value, field_infos, mhz_text,
    name_list, radio_id_value, talkgroup_value,
};
use crate::model::{
    CallType, Channel, Codeplug, Id, IdAllocator, Mode, RadioId, ScanList, Talkgroup,
    TalkgroupList, Zone,
};

/// What to do with an incoming item that has the same name as an existing item of its kind (and
/// is not identical to it).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Resolution {
    /// Keep the existing item and skip the incoming one; references to it use the existing item.
    #[default]
    KeepExisting,
    /// Add the incoming item under a unique name ("Name 2").
    KeepBoth,
    /// Replace the content of the existing item (it keeps its id and position).
    Replace,
    /// Zones, scan lists, and talkgroup lists only: the existing members, then the incoming ones
    /// that are not in it yet. Anything else is treated as `KeepExisting`, with a warning.
    Combine,
}

/// An incoming item that matches an existing one by kind and name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conflict {
    pub kind: ItemKind,
    /// The id in the incoming codeplug (what [`ItemResolution::id`] names).
    pub incoming_id: Id,
    /// The id of the existing item in the result. If that item came from the incoming codeplug
    /// too (a name used twice there), the id it gets when merging with `KeepExisting`.
    pub existing_id: Id,
    /// The incoming item's name.
    pub name: String,
    /// Same content apart from id and where it was read from: merged without asking.
    pub identical: bool,
    pub existing_summary: String,
    pub incoming_summary: String,
    /// What differs beyond the summaries, in words an operator can read ("TX tone: 100.0 here,
    /// 123.0 in the new one"): the first few, then "and N more". Empty when identical (and for
    /// differences the editor has no field for).
    pub differences: Vec<String>,
}

/// A resolution for one incoming item, overriding the default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemResolution {
    pub kind: ItemKind,
    /// The id in the incoming codeplug.
    pub id: Id,
    pub resolution: Resolution,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeOptions {
    /// For conflicts without a resolution of their own.
    #[serde(default)]
    pub default: Resolution,
    #[serde(default)]
    pub per_item: Vec<ItemResolution>,
}

// --- items -------------------------------------------------------------------------------------

/// What merging needs to know about each kind of item.
trait Mergeable: Item {
    const KIND: ItemKind;

    /// Calls `map(kind of the target, field, target id)` for every reference in the item and
    /// stores the result; `None` removes the reference.
    fn map_refs(&mut self, map: &mut dyn FnMut(ItemKind, &'static str, &Id) -> Option<Id>);

    /// The members of a zone, scan list, or talkgroup list.
    fn members_mut(&mut self) -> Option<&mut Vec<Id>> {
        None
    }

    /// A few words for the conflict table.
    fn summary(&self) -> String;

    /// The typed value of one editor field (`None`: it does not apply to this item), for
    /// describing differences. Lists have no fields of their own to compare but `members`.
    fn field_value(&self, _info: &FieldInfo, _ctx: &Context) -> Option<FieldValue> {
        None
    }

    /// The members of a zone, scan list, or talkgroup list.
    fn members(&self) -> &[Id] {
        &[]
    }

    /// A reference that can't be compared by id yet when items are decided (see the module
    /// comment): a channel's scan list.
    fn soft_ref(&self) -> Option<&Id> {
        None
    }

    fn clear_soft_ref(&mut self) {}
}

fn map_slot(
    slot: &mut Option<Id>,
    kind: ItemKind,
    field: &'static str,
    map: &mut dyn FnMut(ItemKind, &'static str, &Id) -> Option<Id>,
) {
    let new = slot.as_ref().and_then(|id| map(kind, field, id));
    *slot = new;
}

fn map_members(
    members: &mut Vec<Id>,
    kind: ItemKind,
    field: &'static str,
    map: &mut dyn FnMut(ItemKind, &'static str, &Id) -> Option<Id>,
) {
    *members = members.iter().filter_map(|m| map(kind, field, m)).collect();
}

/// "1 channel", "12 channels".
fn count_text(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

impl Mergeable for Channel {
    const KIND: ItemKind = ItemKind::Channel;

    fn map_refs(&mut self, map: &mut dyn FnMut(ItemKind, &'static str, &Id) -> Option<Id>) {
        if let Mode::Dmr(dmr) = &mut self.mode {
            map_slot(&mut dmr.talkgroup, ItemKind::Talkgroup, "talkgroup", map);
            map_slot(
                &mut dmr.talkgroup_list,
                ItemKind::TalkgroupList,
                "talkgroup_list",
                map,
            );
            map_slot(&mut dmr.radio_id, ItemKind::RadioId, "radio_id", map);
        }
        map_slot(
            &mut self.scan.scan_list,
            ItemKind::ScanList,
            "scan_list",
            map,
        );
    }

    fn summary(&self) -> String {
        format!(
            "{} MHz {}",
            mhz_text(self.rx_frequency.hz(), 3),
            self.mode.kind()
        )
    }

    fn field_value(&self, info: &FieldInfo, ctx: &Context) -> Option<FieldValue> {
        channel_value(self, info, ctx)
    }

    fn soft_ref(&self) -> Option<&Id> {
        self.scan.scan_list.as_ref()
    }

    fn clear_soft_ref(&mut self) {
        self.scan.scan_list = None;
    }
}

impl Mergeable for Zone {
    const KIND: ItemKind = ItemKind::Zone;

    fn map_refs(&mut self, map: &mut dyn FnMut(ItemKind, &'static str, &Id) -> Option<Id>) {
        map_members(&mut self.channels, ItemKind::Channel, "channels", map);
    }

    fn members_mut(&mut self) -> Option<&mut Vec<Id>> {
        Some(&mut self.channels)
    }

    fn members(&self) -> &[Id] {
        &self.channels
    }

    fn summary(&self) -> String {
        count_text(self.channels.len(), "channel")
    }
}

impl Mergeable for ScanList {
    const KIND: ItemKind = ItemKind::ScanList;

    fn map_refs(&mut self, map: &mut dyn FnMut(ItemKind, &'static str, &Id) -> Option<Id>) {
        map_members(&mut self.channels, ItemKind::Channel, "channels", map);
    }

    fn members_mut(&mut self) -> Option<&mut Vec<Id>> {
        Some(&mut self.channels)
    }

    fn members(&self) -> &[Id] {
        &self.channels
    }

    fn summary(&self) -> String {
        count_text(self.channels.len(), "channel")
    }
}

impl Mergeable for Talkgroup {
    const KIND: ItemKind = ItemKind::Talkgroup;

    fn map_refs(&mut self, _map: &mut dyn FnMut(ItemKind, &'static str, &Id) -> Option<Id>) {}

    fn summary(&self) -> String {
        let call = match self.call_type {
            CallType::Group => "group call",
            CallType::Private => "private call",
            CallType::AllCall => "all call",
        };
        format!("TG {}, {call}", self.number.value())
    }

    fn field_value(&self, info: &FieldInfo, ctx: &Context) -> Option<FieldValue> {
        talkgroup_value(self, info, ctx)
    }
}

impl Mergeable for TalkgroupList {
    const KIND: ItemKind = ItemKind::TalkgroupList;

    fn map_refs(&mut self, map: &mut dyn FnMut(ItemKind, &'static str, &Id) -> Option<Id>) {
        map_members(&mut self.talkgroups, ItemKind::Talkgroup, "talkgroups", map);
    }

    fn members_mut(&mut self) -> Option<&mut Vec<Id>> {
        Some(&mut self.talkgroups)
    }

    fn members(&self) -> &[Id] {
        &self.talkgroups
    }

    fn summary(&self) -> String {
        count_text(self.talkgroups.len(), "talkgroup")
    }
}

impl Mergeable for RadioId {
    const KIND: ItemKind = ItemKind::RadioId;

    fn map_refs(&mut self, _map: &mut dyn FnMut(ItemKind, &'static str, &Id) -> Option<Id>) {}

    fn summary(&self) -> String {
        self.number.value().to_string()
    }

    fn field_value(&self, info: &FieldInfo, _ctx: &Context) -> Option<FieldValue> {
        radio_id_value(self, info)
    }
}

/// "A here, B in the new one" for each field that differs between two items of the same kind,
/// using the editor's labels and display text. References are compared by the name of what they
/// refer to (the ids differ between codeplugs); the name is not compared (it matched already),
/// nor are calculated columns.
fn differences<T: Mergeable>(
    existing: &T,
    incoming: &T,
    ctx: &Context,
    diverged: &Diverged,
) -> Vec<String> {
    let mut found = Vec::new();
    for info in field_infos(T::KIND) {
        if info.key == "name" || info.field_type == FieldType::Derived {
            continue;
        }
        // A field that applies to only one of them (a tone on an FM channel but not a DMR one)
        // is already visible in the mode.
        let (Some(a), Some(b)) = (
            existing.field_value(info, ctx),
            incoming.field_value(info, ctx),
        ) else {
            continue;
        };
        let (mut shown_a, _) = a.format(info, ctx);
        let (mut shown_b, _) = b.format(info, ctx);
        let mut same = match (&a, &b) {
            (FieldValue::Ref(_), FieldValue::Ref(_)) => name_key(&shown_a) == name_key(&shown_b),
            _ => a == b,
        };
        // A reference to an item that was skipped in favor of a different existing one with
        // the same name is a difference even though the names match: show what each is.
        if let (FieldValue::Ref(old), FieldValue::Ref(Some(new)), Some(kind)) =
            (&a, &b, info.reference)
            && let Some(d) = diverged.get(&(kind, new.clone()))
        {
            if old.as_ref() == Some(&d.existing_id) {
                shown_a = d.existing.clone();
            }
            shown_b = d.incoming.clone();
            same = false;
        }
        if !same {
            found.push(format!(
                "{}: {} here, {} in the new one",
                info.label,
                or_none(shown_a),
                or_none(shown_b)
            ));
        }
    }
    found.extend(member_differences(existing, incoming, ctx));
    found.extend(diverged_members(incoming, diverged));
    found
}

/// The kind of item the members of a zone, scan list, or talkgroup list are.
fn member_kind(kind: ItemKind) -> Option<ItemKind> {
    match kind {
        ItemKind::Zone | ItemKind::ScanList => Some(ItemKind::Channel),
        ItemKind::TalkgroupList => Some(ItemKind::Talkgroup),
        _ => None,
    }
}

/// Members of the incoming list that were skipped in favor of a different existing item with
/// the same name. The names match, so [`member_differences`] does not see them.
fn diverged_members<T: Mergeable>(incoming: &T, diverged: &Diverged) -> Vec<String> {
    let Some(kind) = member_kind(T::KIND) else {
        return Vec::new();
    };
    incoming
        .members()
        .iter()
        .filter_map(|id| diverged.get(&(kind, id.clone())))
        .map(|d| {
            format!(
                "{}: {} here, {} in the new one",
                members_label(T::KIND),
                d.existing,
                d.incoming
            )
        })
        .collect()
}

fn members_label(kind: ItemKind) -> &'static str {
    field_infos(kind)
        .iter()
        .find(|f| f.key == "members")
        .map_or("Members", |f| f.label)
}

fn or_none(text: String) -> String {
    if text.is_empty() { "none".into() } else { text }
}

/// How the members of two lists differ, by name: those only in one of them, or just the order.
fn member_differences<T: Mergeable>(existing: &T, incoming: &T, ctx: &Context) -> Option<String> {
    let member_kind = member_kind(T::KIND)?;
    let label = members_label(T::KIND);
    let names = |item: &T| -> Vec<String> {
        item.members()
            .iter()
            .map(|id| ctx.name(member_kind, id).unwrap_or(id.as_str()).to_string())
            .collect()
    };
    let (mine, theirs) = (names(existing), names(incoming));
    let keys =
        |names: &[String]| -> HashSet<String> { names.iter().map(|n| name_key(n)).collect() };
    let (mine_keys, their_keys) = (keys(&mine), keys(&theirs));
    let only = |names: &[String], other: &HashSet<String>| -> Vec<String> {
        names
            .iter()
            .filter(|n| !other.contains(&name_key(n)))
            .cloned()
            .collect()
    };
    let (only_here, only_new) = (only(&mine, &their_keys), only(&theirs, &mine_keys));
    let mut parts = Vec::new();
    if !only_here.is_empty() {
        parts.push(format!("only here: {}", name_list(&only_here)));
    }
    if !only_new.is_empty() {
        parts.push(format!("only in the new one: {}", name_list(&only_new)));
    }
    if parts.is_empty()
        && mine
            .iter()
            .map(|n| name_key(n))
            .ne(theirs.iter().map(|n| name_key(n)))
    {
        return Some(format!("{label}: in a different order"));
    }
    (!parts.is_empty()).then(|| format!("{label} {}", parts.join("; ")))
}

/// The first `max` differences, then "and N more".
fn limited(all: &[String], max: usize) -> Vec<String> {
    let mut shown: Vec<String> = all.iter().take(max).cloned().collect();
    if all.len() > max {
        shown.push(format!("and {} more", all.len().saturating_sub(max)));
    }
    shown
}

/// What items are matched by: the name without surrounding spaces, ignoring case. Items with
/// no name are not matched with anything.
fn name_key(name: &str) -> String {
    name.trim().to_lowercase()
}

/// Positions in the result of the items with each name key (several if the base itself has
/// duplicates).
type NameIndex = HashMap<String, Vec<usize>>;

/// An incoming item that was skipped in favor of an existing item with the same name but
/// different content. Whatever referred to it now refers to the existing one, which is not what
/// the incoming codeplug had, so this is reported and such referrers are never "identical".
struct Divergence {
    /// The incoming item as text: `"Local" (TG 92, group call)`.
    incoming: String,
    existing_id: Id,
    existing: String,
}

/// By (kind, working-space id of the incoming item).
type Diverged = HashMap<(ItemKind, Id), Divergence>;

/// `"Local" (TG 92, group call)`: a name and its summary, to tell two items apart.
fn describe(name: &str, summary: &str) -> String {
    format!("\"{}\" ({summary})", name.trim())
}

// --- the merge ---------------------------------------------------------------------------------

/// Everything a merge produces.
pub(crate) struct Merged {
    pub codeplug: Codeplug,
    pub conflicts: Vec<Conflict>,
    /// Ids of the items that were added (new items and renamed copies).
    pub created: Vec<Id>,
    pub diagnostics: Diagnostics,
}

#[derive(Default)]
struct Engine {
    default: Resolution,
    /// Resolutions by (kind, incoming id).
    resolutions: HashMap<(ItemKind, Id), Resolution>,
    /// Incoming id -> id of the item in the working space (see the module comment).
    assigned: HashMap<(ItemKind, Id), Id>,
    /// Working-space id of an incoming item that was not added -> the existing item to use.
    redirect: HashMap<(ItemKind, Id), Id>,
    /// The part of `redirect` where the existing item has different content.
    diverged: Diverged,
    /// Normalized names of all scan lists, base and incoming, by id.
    scan_names: HashMap<Id, String>,
    /// Items that came from the incoming codeplug (added, replaced, or combined).
    touched: HashSet<(ItemKind, Id)>,
    conflicts: Vec<Conflict>,
    created: Vec<Id>,
    diags: Diagnostics,
}

/// Merges `incoming` into a copy of `base`.
pub(crate) fn run(base: &Codeplug, incoming: &Codeplug, options: &MergeOptions) -> Merged {
    let mut result = base.clone();
    let mut inc = incoming.clone();
    let mut engine = Engine {
        default: options.default,
        resolutions: options
            .per_item
            .iter()
            .map(|r| ((r.kind, r.id.clone()), r.resolution))
            .collect(),
        ..Engine::default()
    };

    // 1. Final ids.
    let radio_ids = engine.assign_ids(&result.radio_ids, &mut inc.radio_ids);
    let talkgroups = engine.assign_ids(&result.talkgroups, &mut inc.talkgroups);
    let talkgroup_lists = engine.assign_ids(&result.talkgroup_lists, &mut inc.talkgroup_lists);
    let channels = engine.assign_ids(&result.channels, &mut inc.channels);
    let scan_lists = engine.assign_ids(&result.scan_lists, &mut inc.scan_lists);
    let zones = engine.assign_ids(&result.zones, &mut inc.zones);
    engine.check_resolutions(options);
    for list in result.scan_lists.iter().chain(&inc.scan_lists) {
        engine
            .scan_names
            .insert(list.id.clone(), name_key(&list.name));
    }

    // Names for describing differences: base and incoming items under their working-space ids.
    let named = Codeplug {
        channels: result
            .channels
            .iter()
            .chain(&inc.channels)
            .cloned()
            .collect(),
        scan_lists: result
            .scan_lists
            .iter()
            .chain(&inc.scan_lists)
            .cloned()
            .collect(),
        talkgroups: result
            .talkgroups
            .iter()
            .chain(&inc.talkgroups)
            .cloned()
            .collect(),
        talkgroup_lists: result
            .talkgroup_lists
            .iter()
            .chain(&inc.talkgroup_lists)
            .cloned()
            .collect(),
        radio_ids: result
            .radio_ids
            .iter()
            .chain(&inc.radio_ids)
            .cloned()
            .collect(),
        ..Codeplug::default()
    };
    let ctx = Context::new(&named);

    // 2. Decisions, in the order of what refers to what.
    engine.merge_kind(&mut result.radio_ids, inc.radio_ids, radio_ids, &ctx);
    engine.merge_kind(&mut result.talkgroups, inc.talkgroups, talkgroups, &ctx);
    engine.merge_kind(
        &mut result.talkgroup_lists,
        inc.talkgroup_lists,
        talkgroup_lists,
        &ctx,
    );
    engine.merge_kind(&mut result.channels, inc.channels, channels, &ctx);
    engine.merge_kind(&mut result.scan_lists, inc.scan_lists, scan_lists, &ctx);
    engine.merge_kind(&mut result.zones, inc.zones, zones, &ctx);

    // 3. References in what came from the incoming codeplug.
    let mut warnings = Diagnostics::new();
    warnings.extend(engine.finish(&mut result.radio_ids));
    warnings.extend(engine.finish(&mut result.talkgroups));
    warnings.extend(engine.finish(&mut result.talkgroup_lists));
    warnings.extend(engine.finish(&mut result.channels));
    warnings.extend(engine.finish(&mut result.scan_lists));
    warnings.extend(engine.finish(&mut result.zones));
    engine.diags.extend(warnings);

    // Settings the model doesn't cover belong to one driver; the base's are kept.
    if !inc.extras.is_empty() && inc.extras != base.extras {
        engine.diags.push(
            Diagnostic::new(
                Code::MergeExtrasDropped,
                "The codeplug being merged has driver-specific settings, which were not merged.",
            )
            .help("The settings of the first codeplug are kept. Items keep their own driver-specific data."),
        );
    }

    Merged {
        codeplug: result,
        conflicts: engine.conflicts,
        created: engine.created,
        diagnostics: engine.diags,
    }
}

impl Engine {
    /// Gives every incoming item of a kind its working-space id: its own if no base item and
    /// no earlier incoming item has it, else a new one. Returns the original ids.
    fn assign_ids<T: Mergeable>(&mut self, base: &[T], incoming: &mut [T]) -> Vec<Id> {
        let mut ids = IdAllocator::new();
        for item in base {
            ids.reserve(item.id());
        }
        let originals: Vec<Id> = incoming.iter().map(|i| i.id().clone()).collect();
        // Reserve all the free ids first, so a re-allocated id never takes one that a later
        // item keeps.
        let free: Vec<bool> = originals.iter().map(|id| ids.reserve(id)).collect();
        for ((item, original), free) in incoming.iter_mut().zip(&originals).zip(free) {
            let id = if free {
                original.clone()
            } else {
                ids.allocate(item.name(), T::KIND.noun())
            };
            // With a repeated id, references mean the first item.
            self.assigned
                .entry((T::KIND, original.clone()))
                .or_insert_with(|| id.clone());
            item.set_id(id);
        }
        originals
    }

    fn check_resolutions(&mut self, options: &MergeOptions) {
        for r in &options.per_item {
            if !self.assigned.contains_key(&(r.kind, r.id.clone())) {
                self.diags.push(
                    Diagnostic::new(
                        Code::MergeUnknownItem,
                        format!(
                            "The codeplug being merged has no {} with the id \"{}\", so the resolution for it was ignored.",
                            r.kind.noun(),
                            r.id
                        ),
                    )
                    .help("Check the item's id."),
                );
            }
        }
    }

    /// Where a reference to an incoming item should point now.
    fn redirected(&self, kind: ItemKind, id: &Id) -> Id {
        self.redirect.get(&(kind, id.clone())).unwrap_or(id).clone()
    }

    /// The content that decides whether two items are identical: the item without its id,
    /// provenance, and scan list (see [`Self::same_soft_ref`]), with references redirected so
    /// they compare by what they point at. Also whether it refers to an item that was
    /// redirected to a different existing one: it can't be identical to anything then.
    fn comparable<T: Mergeable>(&self, item: &T) -> (T, bool) {
        let mut copy = item.clone();
        copy.set_id(Id::new(""));
        copy.forget_provenance();
        copy.clear_soft_ref();
        let mut uses_diverged = false;
        copy.map_refs(&mut |kind, _, id| {
            uses_diverged |= self.diverged.contains_key(&(kind, id.clone()));
            Some(self.redirected(kind, id))
        });
        (copy, uses_diverged)
    }

    /// Whether the soft references (see the module comment) of two items match: the same item,
    /// or scan lists with the same name. Scan lists without a name match nothing but themselves.
    fn same_soft_ref<T: Mergeable>(&self, x: &T, existing: &T) -> bool {
        match (x.soft_ref(), existing.soft_ref()) {
            (None, None) => true,
            (Some(a), Some(b)) => {
                a == b
                    || matches!(
                        (self.scan_names.get(a), self.scan_names.get(b)),
                        (Some(a), Some(b)) if a == b && !a.is_empty()
                    )
            }
            _ => false,
        }
    }

    /// Decides what happens to each incoming item of one kind.
    fn merge_kind<T: Mergeable>(
        &mut self,
        result: &mut Vec<T>,
        mut incoming: Vec<T>,
        originals: Vec<Id>,
        ctx: &Context,
    ) {
        // The incoming references move to the working space; those to missing items go.
        for item in &mut incoming {
            let (owner, name) = (item.id().clone(), item.name().to_string());
            item.map_refs(&mut |kind, field, id| {
                let found = self.assigned.get(&(kind, id.clone())).cloned();
                if found.is_none() {
                    self.diags.push(
                        Diagnostic::new(
                            Code::MergeReferenceDropped,
                            format!(
                                "The {} \"{name}\" in the codeplug being merged refers to the {} \"{id}\", which is not in it; the reference was left out.",
                                T::KIND.noun(),
                                kind.noun()
                            ),
                        )
                        .item(T::KIND, owner.as_str(), &name)
                        .field(field)
                        .help("Check the codeplug being merged; its file may be damaged or incomplete."),
                    );
                }
                found
            });
        }

        let mut index = NameIndex::new();
        for (i, item) in result.iter().enumerate() {
            Engine::index(&mut index, item.name(), i);
        }
        // The comparable content of each item in `result` (parallel to it), made once so that
        // comparing an incoming item with many same-named ones copies nothing.
        let mut suffixes = HashMap::new();
        let mut known: Vec<T> = result.iter().map(|e| self.comparable(e).0).collect();

        for (mut x, original) in incoming.into_iter().zip(originals) {
            let (content, uses_diverged) = self.comparable(&x);
            let candidates: &[usize] = index.get(&name_key(x.name())).map_or(&[], Vec::as_slice);
            // The first identical item wins; otherwise the first item with the name conflicts.
            let identical_at = if uses_diverged {
                None
            } else {
                candidates.iter().copied().find(|&i| {
                    matches!((known.get(i), result.get(i)), (Some(k), Some(e))
                        if *k == content && self.same_soft_ref(&x, e))
                })
            };
            let found = identical_at
                .map(|i| (i, true))
                .or_else(|| candidates.first().map(|&i| (i, false)));
            let Some((position, identical)) = found else {
                known.push(content);
                self.add(result, &mut index, x);
                continue;
            };
            let Some(existing) = result.get(position) else {
                continue;
            };
            let existing_id = existing.id().clone();
            let all_differences = if identical {
                Vec::new()
            } else {
                differences(existing, &x, ctx, &self.diverged)
            };
            let conflict = Conflict {
                kind: T::KIND,
                incoming_id: original.clone(),
                existing_id: existing_id.clone(),
                name: x.name().to_string(),
                identical,
                existing_summary: existing.summary(),
                incoming_summary: x.summary(),
                differences: limited(&all_differences, 6),
            };
            let resolution = self
                .resolutions
                .get(&(T::KIND, original))
                .copied()
                .unwrap_or(self.default);
            self.conflicts.push(conflict.clone());

            let working_id = x.id().clone();
            // For `KeepExisting` and what falls back to it: references to the incoming item
            // now use a different item, which has to be told apart from an identical one.
            let divergence = Divergence {
                incoming: describe(x.name(), &conflict.incoming_summary),
                existing_id: existing_id.clone(),
                existing: describe(existing.name(), &conflict.existing_summary),
            };
            let point_at_existing = |engine: &mut Engine| {
                engine
                    .redirect
                    .insert((T::KIND, working_id.clone()), existing_id.clone());
            };
            if identical {
                point_at_existing(self);
                self.report(&conflict, Code::IdenticalMerged, format!(
                    "The {} \"{}\" is already in the codeplug with the same settings; the new copy was merged into it.",
                    T::KIND.noun(), conflict.name,
                ), None);
                continue;
            }
            // The messages stay short: three differences at most.
            let details = limited(&all_differences, 3);
            let details = if details.is_empty() {
                String::new()
            } else {
                format!("; {}", details.join("; "))
            };
            let differs = format!(
                "The {} \"{}\" is in both codeplugs but differs ({} here, {} in the new one{details})",
                T::KIND.noun(),
                conflict.name,
                conflict.existing_summary,
                conflict.incoming_summary
            );
            match resolution {
                Resolution::KeepExisting => {
                    point_at_existing(self);
                    self.diverged.insert((T::KIND, working_id), divergence);
                    self.report(
                        &conflict,
                        Code::ExistingKept,
                        format!("{differs}; the existing one was kept and the new one skipped."),
                        Some("To keep both, or to use the new one, choose \"keep both\" or \"replace\" for this item."),
                    );
                }
                Resolution::KeepBoth => {
                    let name = unique_name(&index, x.name(), &mut suffixes);
                    x.set_name(name.clone());
                    known.push(self.comparable(&x).0);
                    self.add(result, &mut index, x);
                    self.report(
                        &conflict,
                        Code::BothKept,
                        format!(
                            "{differs}; both were kept, and the new one was renamed to \"{name}\"."
                        ),
                        Some("Rename one of them if the names are confusing."),
                    );
                }
                Resolution::Replace => {
                    point_at_existing(self);
                    x.set_id(existing_id.clone());
                    if let Some(slot) = result.get_mut(position) {
                        *slot = x;
                        self.touched.insert((T::KIND, existing_id));
                        if let Some(k) = known.get_mut(position) {
                            *k = content;
                        }
                    }
                    self.report(
                        &conflict,
                        Code::ExistingReplaced,
                        format!("{differs}; the existing one was replaced by the new one."),
                        Some("Where the existing one was used, the new one is used now."),
                    );
                }
                Resolution::Combine => {
                    point_at_existing(self);
                    let theirs = x.members_mut().map(std::mem::take);
                    let mine = result.get_mut(position).and_then(|e| e.members_mut());
                    if let (Some(theirs), Some(mine)) = (theirs, mine) {
                        // Members that are in both are removed afterwards (see `finish`).
                        mine.extend(theirs);
                        self.touched.insert((T::KIND, existing_id));
                        if let (Some(k), Some(e)) = (known.get_mut(position), result.get(position))
                        {
                            *k = self.comparable(e).0;
                        }
                        self.report(
                            &conflict,
                            Code::ListsCombined,
                            format!(
                                "The {} \"{}\" is in both codeplugs; its members were combined.",
                                T::KIND.noun(),
                                conflict.name
                            ),
                            None,
                        );
                    } else {
                        self.diverged.insert((T::KIND, working_id), divergence);
                        self.report(
                            &conflict,
                            Code::CombineNotApplicable,
                            format!("{differs}, but only zones, scan lists, and talkgroup lists can be combined; the existing one was kept and the new one skipped."),
                            Some("Choose \"keep both\" or \"replace\" for this item instead."),
                        );
                    }
                }
            }
        }
    }

    fn index(index: &mut NameIndex, name: &str, position: usize) {
        let key = name_key(name);
        if !key.is_empty() {
            index.entry(key).or_default().push(position);
        }
    }

    /// Appends an incoming item to the result.
    fn add<T: Mergeable>(&mut self, result: &mut Vec<T>, index: &mut NameIndex, item: T) {
        Engine::index(index, item.name(), result.len());
        self.created.push(item.id().clone());
        self.touched.insert((T::KIND, item.id().clone()));
        result.push(item);
    }

    fn report(&mut self, conflict: &Conflict, code: Code, message: String, help: Option<&str>) {
        let mut d = Diagnostic::new(code, message).item(
            conflict.kind,
            conflict.existing_id.as_str(),
            &conflict.name,
        );
        if let Some(help) = help {
            d = d.help(help);
        }
        if code == Code::BothKept || code == Code::ExistingReplaced {
            d = d.change(&conflict.existing_summary, &conflict.incoming_summary);
        }
        self.diags.push(d);
    }

    /// Redirects the references of the items that came from the incoming codeplug, and removes
    /// repeated members from their lists (combining lists can repeat one). Returns a warning for
    /// each item that now uses an existing item that differs from the one it was made for.
    fn finish<T: Mergeable>(&self, items: &mut [T]) -> Diagnostics {
        let mut warnings = Diagnostics::new();
        for item in items.iter_mut() {
            if !self.touched.contains(&(T::KIND, item.id().clone())) {
                continue;
            }
            let mut swapped: Vec<(ItemKind, &Divergence)> = Vec::new();
            item.map_refs(&mut |kind, _, id| {
                if let Some(d) = self.diverged.get(&(kind, id.clone())) {
                    swapped.push((kind, d));
                }
                Some(self.redirected(kind, id))
            });
            if let Some(members) = item.members_mut() {
                let mut seen = HashSet::new();
                members.retain(|m| seen.insert(m.clone()));
            }
            if !swapped.is_empty() {
                warnings.push(reference_warning(T::KIND, item, &swapped));
            }
        }
        warnings
    }
}

/// M0010: `item` refers to existing items instead of the different ones it was made for.
fn reference_warning<T: Mergeable>(
    kind: ItemKind,
    item: &T,
    swapped: &[(ItemKind, &Divergence)],
) -> Diagnostic {
    let part =
        |(kind, _): &(ItemKind, &Divergence), text: &str| format!("the {} {text}", kind.noun());
    let before: Vec<String> = swapped.iter().map(|s| part(s, &s.1.incoming)).collect();
    let after: Vec<String> = swapped.iter().map(|s| part(s, &s.1.existing)).collect();
    // The message stays short: three references at most.
    let (before, after) = (limited(&before, 3), limited(&after, 3));
    Diagnostic::new(
        Code::MergeReferenceRedirected,
        format!(
            "The {} \"{}\" from the codeplug being merged now uses an existing item with the same name but different settings: {} instead of {}.",
            kind.noun(),
            item.name(),
            after.join("; "),
            before.join("; "),
        ),
    )
    .item(kind, item.id().as_str(), item.name())
    .help("To use the new item instead, merge again and choose \"keep both\" or \"replace\" for it.")
    .change(before.join("; "), after.join("; "))
}

/// "Name 2", or "Name 3" if that is taken too, and so on. `tried` remembers the last number
/// used per name, so thousands of items with one name don't each count up from 2 again.
fn unique_name(index: &NameIndex, name: &str, tried: &mut HashMap<String, u32>) -> String {
    let base = name.trim();
    let last = tried.entry(name_key(base)).or_insert(1);
    let found = (last.saturating_add(1)..)
        .map(|n| (n, format!("{base} {n}")))
        .find(|(_, candidate)| !index.contains_key(&name_key(candidate)));
    match found {
        Some((n, candidate)) => {
            *last = n;
            candidate
        }
        None => format!("{base} copy"),
    }
}

// --- public operations -------------------------------------------------------------------------

/// The incoming items that match an existing item by kind and name, in the order the merge
/// meets them (including identical ones, which [`merge`] settles without asking). Incoming items
/// that share a name with an earlier incoming item are conflicts too. `identical` is judged as
/// if every earlier conflict were resolved with `KeepExisting`: an item that refers to a
/// skipped, differing item is never identical then. With `Replace`, it can turn out identical
/// after all (the existing item now has the incoming content).
pub fn conflicts(base: &Codeplug, incoming: &Codeplug) -> Vec<Conflict> {
    run(base, incoming, &MergeOptions::default()).conflicts
}

/// Merges `incoming` into a copy of `base`, resolving conflicts with `options`. The result keeps
/// the base's `source` and driver-specific settings; items are the base's, then the incoming
/// ones, kind by kind.
pub fn merge(base: &Codeplug, incoming: &Codeplug, options: &MergeOptions) -> Outcome<Codeplug> {
    let merged = run(base, incoming, options);
    Outcome {
        value: Some(merged.codeplug),
        diagnostics: merged.diagnostics,
    }
}

/// Merges the codeplugs in order into the first one, with `default` for every conflict. No
/// codeplugs give an empty one.
pub fn merge_all(codeplugs: &[Codeplug], default: Resolution) -> Outcome<Codeplug> {
    let options = MergeOptions {
        default,
        per_item: Vec::new(),
    };
    let mut codeplugs = codeplugs.iter();
    let mut result = codeplugs.next().cloned().unwrap_or_default();
    let mut diagnostics = Diagnostics::new();
    for next in codeplugs {
        let merged = run(&result, next, &options);
        diagnostics.extend(merged.diagnostics);
        result = merged.codeplug;
    }
    Outcome {
        value: Some(result),
        diagnostics,
    }
}
