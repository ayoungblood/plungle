//! The edit commands and what each one does to a codeplug.
//!
//! [`apply_edit`] mutates the codeplug it is given and may stop halfway with an error; the
//! [`super::Session`] therefore applies edits to a copy and only keeps the copy on success.
//! Side effects beyond what the user targeted (references removed, settings dropped) are
//! reported as diagnostics (R-EDIT-09).

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use super::access;
use super::fields::{FieldInfo, field_infos, find_field};
use super::items::{self, list, list_mut, name_list, resolve, unknown_id};
use super::mode::change_mode;
use super::value::{FieldValue, mhz_text, parse_value};
use crate::diagnostics::{Code, Diagnostic, Diagnostics, Fatal, ItemKind};
use crate::model::{
    CallType, Channel, ChannelScan, Codeplug, Extras, FmSettings, Id, IdAllocator, Mode, ModeKind,
    RadioId, ScanList, Talkgroup, TalkgroupList, Zone,
};
use crate::values::{DmrNumber, Frequency, Power, Squelch, Timeout};

/// One change to the working copy. Serialized with `"op"` naming the command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Edit {
    /// A new item from field values (text as the user would type it). `at` is its position
    /// (default: the end). Missing values get defaults; the name is required, a channel needs
    /// `rx_frequency`, a talkgroup or radio ID needs `number`. A zone, scan list, or talkgroup
    /// list can start with `members` (checked like `add_members`); other kinds reject them.
    Add {
        kind: ItemKind,
        #[serde(default)]
        at: Option<usize>,
        #[serde(default)]
        values: BTreeMap<String, String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        members: Vec<Id>,
    },
    /// Copies inserted after their originals, with new ids and unique names ("Name 2").
    /// With `with_membership`, each copy joins the lists its original is in, right after it.
    Duplicate {
        kind: ItemKind,
        ids: Vec<Id>,
        #[serde(default)]
        with_membership: bool,
    },
    /// Removes items and every reference to them.
    Delete { kind: ItemKind, ids: Vec<Id> },
    /// Sets one field of one or more items to the text the user typed.
    Set {
        kind: ItemKind,
        ids: Vec<Id>,
        field: String,
        value: String,
    },
    /// Moves the items, as a block in their current relative order, to start at index `to`
    /// of the resulting list (clamped).
    Move {
        kind: ItemKind,
        ids: Vec<Id>,
        to: usize,
    },
    /// Sets the order of all items of a kind; `order` must contain every id exactly once.
    Reorder { kind: ItemKind, order: Vec<Id> },
    /// Replaces the members of a zone, scan list, or talkgroup list.
    SetMembers {
        kind: ItemKind,
        id: Id,
        members: Vec<Id>,
    },
    /// Appends members; those already in the list are skipped.
    AddMembers {
        kind: ItemKind,
        id: Id,
        members: Vec<Id>,
    },
    /// Replaces every occurrence of `find` in the names of the items with `replace` (plain
    /// text, not a pattern). Atomic: if any new name would be empty, nothing changes. Items
    /// whose name does not contain `find` are left alone; each renamed item is reported.
    ReplaceInNames {
        kind: ItemKind,
        ids: Vec<Id>,
        find: String,
        replace: String,
        #[serde(default)]
        match_case: bool,
    },
    /// Applies the edits in order as one step: if any fails, none is applied, and Undo reverts
    /// them all together (a bulk operation, R-EDIT-07). Batches cannot be nested.
    Batch { edits: Vec<Edit> },
}

/// What an applied edit produced.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Applied {
    /// Ids created by `add` and `duplicate` (the page selects them); a batch lists all of them.
    pub created: Vec<Id>,
}

/// Applies `edit` to `codeplug`. On error the codeplug may be half-changed: callers apply to a
/// copy. Warnings and notices about side effects are pushed to `diags`.
pub(crate) fn apply_edit(
    codeplug: &mut Codeplug,
    edit: &Edit,
    diags: &mut Diagnostics,
) -> Result<Applied, Fatal> {
    match edit {
        Edit::Add {
            kind,
            at,
            values,
            members,
        } => add(codeplug, *kind, *at, values, members, diags),
        Edit::Duplicate {
            kind,
            ids,
            with_membership,
        } => duplicate(codeplug, *kind, ids, *with_membership),
        Edit::Delete { kind, ids } => {
            delete(codeplug, *kind, ids, diags).map(|()| Applied::default())
        }
        Edit::Set {
            kind,
            ids,
            field,
            value,
        } => set(codeplug, *kind, ids, field, value, diags).map(|()| Applied::default()),
        Edit::Move { kind, ids, to } => {
            move_items(codeplug, *kind, ids, *to).map(|()| Applied::default())
        }
        Edit::Reorder { kind, order } => {
            reorder(codeplug, *kind, order).map(|()| Applied::default())
        }
        Edit::SetMembers { kind, id, members } => {
            set_members(codeplug, *kind, id, members, diags).map(|()| Applied::default())
        }
        Edit::AddMembers { kind, id, members } => {
            add_members(codeplug, *kind, id, members, diags).map(|()| Applied::default())
        }
        Edit::ReplaceInNames {
            kind,
            ids,
            find,
            replace,
            match_case,
        } => replace_in_names(codeplug, *kind, ids, find, replace, *match_case, diags)
            .map(|()| Applied::default()),
        Edit::Batch { edits } => batch(codeplug, edits, diags),
    }
}

/// Applies the edits one after another. The caller's copy-and-swap makes the whole batch
/// atomic: an error from any edit discards the copy, so nothing is half-applied.
fn batch(cp: &mut Codeplug, edits: &[Edit], diags: &mut Diagnostics) -> Result<Applied, Fatal> {
    let mut applied = Applied::default();
    for edit in edits {
        if matches!(edit, Edit::Batch { .. }) {
            return Err(Diagnostic::new(
                Code::InvalidEdit,
                "A batch cannot contain another batch.",
            )
            .help("Put all the edits in one batch.")
            .into());
        }
        applied.created.extend(apply_edit(cp, edit, diags)?.created);
    }
    Ok(applied)
}

// --- set ---------------------------------------------------------------------------------------

/// An editable field of `kind`, or the error to report.
fn editable_field(kind: ItemKind, key: &str) -> Result<&'static FieldInfo, Fatal> {
    let info = find_field(kind, key).ok_or_else(|| {
        Diagnostic::new(
            Code::UnknownTarget,
            format!("A {} has no field \"{key}\".", kind.noun()),
        )
        .field(key)
    })?;
    if !info.editable {
        return Err(Diagnostic::new(
            Code::UnknownTarget,
            format!("\"{}\" is calculated and cannot be edited.", info.label),
        )
        .field(key)
        .into());
    }
    Ok(info)
}

fn set(
    cp: &mut Codeplug,
    kind: ItemKind,
    ids: &[Id],
    field: &str,
    text: &str,
    diags: &mut Diagnostics,
) -> Result<(), Fatal> {
    let info = editable_field(kind, field)?;
    // Parse once, before touching anything: a bad value changes nothing.
    let value = parse_value(info, text, cp)?;
    let indices = resolve(
        list(cp, kind).ok_or_else(|| items::not_editable(kind))?,
        kind,
        ids,
    )?;
    // Mode changes name dropped references, so they need names; other edits don't.
    let names = if info.key == "mode" {
        cp.names()
    } else {
        Default::default()
    };
    for i in indices {
        match kind {
            ItemKind::Channel => {
                if let Some(ch) = cp.channels.get_mut(i) {
                    let tx_before = ch.tx_frequency;
                    set_channel(ch, info, &value, &names, diags)?;
                    if info.key == "rx_frequency" && ch.tx_frequency != tx_before {
                        report_tx_moved(ch, tx_before, diags);
                    }
                }
            }
            ItemKind::Zone => set_in(cp.zones.get_mut(i), info, &value, access::set_name)?,
            ItemKind::ScanList => set_in(cp.scan_lists.get_mut(i), info, &value, access::set_name)?,
            ItemKind::TalkgroupList => {
                set_in(
                    cp.talkgroup_lists.get_mut(i),
                    info,
                    &value,
                    access::set_name,
                )?;
            }
            ItemKind::Talkgroup => set_in(
                cp.talkgroups.get_mut(i),
                info,
                &value,
                access::set_talkgroup,
            )?,
            ItemKind::RadioId => {
                set_in(cp.radio_ids.get_mut(i), info, &value, access::set_radio_id)?
            }
            ItemKind::Band => return Err(items::not_editable(kind)),
        }
    }
    Ok(())
}

/// Runs a setter on an item that may be missing (it can't be: the indexes were just resolved).
fn set_in<T>(
    item: Option<&mut T>,
    info: &FieldInfo,
    value: &FieldValue,
    setter: fn(&mut T, &FieldInfo, FieldValue) -> Result<(), Fatal>,
) -> Result<(), Fatal> {
    match item {
        Some(item) => setter(item, info, value.clone()),
        None => Ok(()),
    }
}

/// Editing RX moves TX by the same amount; say so, since it changes what the radio transmits on.
fn report_tx_moved(ch: &Channel, before: Frequency, diags: &mut Diagnostics) {
    diags.push(
        Diagnostic::new(
            Code::TxMoved,
            format!(
                "Changing the receive frequency of \"{}\" also moved its transmit frequency, to keep its offset.",
                ch.name
            ),
        )
        .item(ItemKind::Channel, ch.id.as_str(), &ch.name)
        .field("tx_frequency")
        .help("To transmit on a different frequency, set the transmit frequency or the offset.")
        .change(
            format!("{} MHz", mhz_text(before.hz(), 0)),
            format!("{} MHz", mhz_text(ch.tx_frequency.hz(), 0)),
        ),
    );
}

/// Sets a channel field, skipping (and reporting) channels the field does not apply to.
fn set_channel(
    ch: &mut Channel,
    info: &FieldInfo,
    value: &FieldValue,
    names: &crate::model::NameIndex,
    diags: &mut Diagnostics,
) -> Result<(), Fatal> {
    if !info.applies_to(ch.mode.kind()) {
        let modes: Vec<String> = info.modes.iter().map(ToString::to_string).collect();
        diags.push(
            Diagnostic::new(
                Code::FieldNotApplicable,
                format!(
                    "\"{}\" is a {} channel, so \"{}\" does not apply to it; it was left unchanged.",
                    ch.name,
                    ch.mode.kind(),
                    info.label
                ),
            )
            .item(ItemKind::Channel, ch.id.as_str(), &ch.name)
            .field(info.key)
            .help(format!(
                "\"{}\" only applies to {} channels. Change the mode first, or select only those channels.",
                info.label,
                modes.join(" and ")
            )),
        );
        return Ok(());
    }
    if info.key == "mode" {
        let FieldValue::Enum(mode) = value else {
            return Ok(());
        };
        let to = match mode.as_str() {
            "fm" => ModeKind::Fm,
            "am" => ModeKind::Am,
            _ => ModeKind::Dmr,
        };
        change_mode(ch, to, names, diags);
        return Ok(());
    }
    access::set_channel(ch, info, value.clone()).map_err(|fatal| {
        // Say which channel the problem is about (the same text may be applied to many).
        let d = *fatal.0;
        Fatal::from(
            d.item(ItemKind::Channel, ch.id.as_str(), &ch.name)
                .field(info.key),
        )
    })
}

// --- add ---------------------------------------------------------------------------------------

/// What a new item's id is based on when its name has no letters or digits.
fn fallback_slug(kind: ItemKind) -> &'static str {
    match kind {
        ItemKind::Channel => "ch",
        ItemKind::Zone => "zone",
        ItemKind::ScanList => "scan",
        ItemKind::Talkgroup => "tg",
        ItemKind::TalkgroupList => "tg-list",
        _ => "id",
    }
}

/// The fields that must be given to add an item of `kind` (besides defaults for the rest).
fn required_fields(kind: ItemKind) -> &'static [&'static str] {
    match kind {
        ItemKind::Channel => &["name", "rx_frequency"],
        ItemKind::Talkgroup | ItemKind::RadioId => &["name", "number"],
        _ => &["name"],
    }
}

fn add(
    cp: &mut Codeplug,
    kind: ItemKind,
    at: Option<usize>,
    values: &BTreeMap<String, String>,
    members: &[Id],
    diags: &mut Diagnostics,
) -> Result<Applied, Fatal> {
    let count = list(cp, kind)
        .ok_or_else(|| items::not_editable(kind))?
        .count();
    let at = at.unwrap_or(count);
    if at > count {
        return Err(Diagnostic::new(
            Code::InvalidEdit,
            format!(
                "Position {at} is beyond the end of the list ({count} {}s).",
                kind.noun()
            ),
        )
        .help(format!("Use a position from 0 to {count}."))
        .into());
    }
    for key in values.keys() {
        editable_field(kind, key)?;
    }
    for key in required_fields(kind) {
        if values.get(*key).is_none_or(|v| v.trim().is_empty()) {
            let label = find_field(kind, key).map_or(*key, |f| f.label);
            return Err(Diagnostic::new(
                Code::InvalidEdit,
                format!("A new {} needs a value for \"{label}\".", kind.noun()),
            )
            .field(*key)
            .help(format!("Fill in \"{label}\" and try again."))
            .into());
        }
    }

    // Fields are applied in column order, so mode comes before the fields that depend on it and
    // tx_frequency before offset. Parsing needs the codeplug, so parse all values first.
    let mut parsed: Vec<(&'static FieldInfo, FieldValue)> = Vec::new();
    for info in field_infos(kind) {
        if let Some(text) = values.get(info.key) {
            parsed.push((info, parse_value(info, text, cp)?));
        }
    }
    let name = match parsed.iter().find(|(info, _)| info.key == "name") {
        Some((_, FieldValue::Text(name))) => name.clone(),
        _ => String::new(),
    };
    let mut ids = IdAllocator::new();
    for id in list(cp, kind).map(|l| l.ids()).unwrap_or_default() {
        ids.reserve(id);
    }
    let id = ids.allocate(&name, fallback_slug(kind));

    let no_names = Default::default();
    match kind {
        ItemKind::Channel => {
            let mut ch = new_channel(id.clone());
            let sets_tx = parsed
                .iter()
                .any(|(i, _)| i.key == "tx_frequency" || i.key == "offset");
            for (info, value) in &parsed {
                set_channel(&mut ch, info, value, &no_names, diags)?;
                // TX follows RX until the user gives a TX frequency or an offset.
                if info.key == "rx_frequency" && !sets_tx {
                    ch.tx_frequency = ch.rx_frequency;
                }
            }
            insert_at(&mut cp.channels, at, ch);
        }
        ItemKind::Zone => {
            let mut z = Zone {
                id: id.clone(),
                name: String::new(),
                channels: Vec::new(),
                provenance: None,
                extras: Extras::new(),
            };
            apply_all(&mut z, &parsed, access::set_name)?;
            insert_at(&mut cp.zones, at, z);
        }
        ItemKind::ScanList => {
            let mut s = ScanList {
                id: id.clone(),
                name: String::new(),
                channels: Vec::new(),
                provenance: None,
                extras: Extras::new(),
            };
            apply_all(&mut s, &parsed, access::set_name)?;
            insert_at(&mut cp.scan_lists, at, s);
        }
        ItemKind::TalkgroupList => {
            let mut l = TalkgroupList {
                id: id.clone(),
                name: String::new(),
                talkgroups: Vec::new(),
                provenance: None,
                extras: Extras::new(),
            };
            apply_all(&mut l, &parsed, access::set_name)?;
            insert_at(&mut cp.talkgroup_lists, at, l);
        }
        ItemKind::Talkgroup => {
            let mut t = Talkgroup {
                id: id.clone(),
                name: String::new(),
                number: DmrNumber::ALL_CALL,
                call_type: CallType::Group,
                alert: false,
                provenance: None,
                extras: Extras::new(),
            };
            apply_all(&mut t, &parsed, access::set_talkgroup)?;
            insert_at(&mut cp.talkgroups, at, t);
        }
        ItemKind::RadioId => {
            let mut r = RadioId {
                id: id.clone(),
                name: String::new(),
                number: DmrNumber::ALL_CALL,
                provenance: None,
                extras: Extras::new(),
            };
            apply_all(&mut r, &parsed, access::set_radio_id)?;
            insert_at(&mut cp.radio_ids, at, r);
        }
        ItemKind::Band => return Err(items::not_editable(kind)),
    }
    if !members.is_empty() {
        add_members(cp, kind, &id, members, diags)?;
    }
    Ok(Applied { created: vec![id] })
}

fn apply_all<T>(
    item: &mut T,
    parsed: &[(&'static FieldInfo, FieldValue)],
    setter: fn(&mut T, &FieldInfo, FieldValue) -> Result<(), Fatal>,
) -> Result<(), Fatal> {
    for (info, value) in parsed {
        setter(item, info, value.clone())?;
    }
    Ok(())
}

/// Inserts at `at` (already checked to be within the list).
fn insert_at<T>(list: &mut Vec<T>, at: usize, item: T) {
    list.insert(at.min(list.len()), item);
}

/// A channel with the defaults of a new FM channel; the caller sets its fields.
fn new_channel(id: Id) -> Channel {
    Channel {
        id,
        name: String::new(),
        rx_frequency: Frequency::from_hz(0),
        tx_frequency: Frequency::from_hz(0),
        rx_only: false,
        power: Power::Default,
        tx_timeout: Timeout::Default,
        tx_permit: Default::default(),
        scan: ChannelScan::default(),
        mode: Mode::Fm(FmSettings {
            bandwidth: FmSettings::NARROW,
            squelch: Squelch::Default,
            rx_tone: None,
            tx_tone: None,
        }),
        provenance: None,
        extras: Extras::new(),
    }
}

// --- duplicate ---------------------------------------------------------------------------------

fn duplicate(
    cp: &mut Codeplug,
    kind: ItemKind,
    ids: &[Id],
    with_membership: bool,
) -> Result<Applied, Fatal> {
    let indices = resolve(
        list(cp, kind).ok_or_else(|| items::not_editable(kind))?,
        kind,
        ids,
    )?;
    let pairs = list_mut(cp, kind)?.duplicate(&indices, fallback_slug(kind));
    if with_membership {
        // Each copy joins the lists of its original, right after it.
        let copies: HashMap<Id, Id> = pairs.iter().cloned().collect();
        match kind {
            ItemKind::Channel => {
                for z in &mut cp.zones {
                    insert_copies(&mut z.channels, &copies);
                }
                for s in &mut cp.scan_lists {
                    insert_copies(&mut s.channels, &copies);
                }
            }
            ItemKind::Talkgroup => {
                for l in &mut cp.talkgroup_lists {
                    insert_copies(&mut l.talkgroups, &copies);
                }
            }
            _ => {}
        }
    }
    Ok(Applied {
        created: pairs.into_iter().map(|(_, copy)| copy).collect(),
    })
}

/// After each member that has a copy, inserts the copy.
fn insert_copies(members: &mut Vec<Id>, copies: &HashMap<Id, Id>) {
    if !members.iter().any(|m| copies.contains_key(m)) {
        return;
    }
    let mut result = Vec::with_capacity(members.len() + copies.len());
    for m in members.drain(..) {
        let copy = copies.get(&m).cloned();
        result.push(m);
        result.extend(copy);
    }
    *members = result;
}

// --- delete ------------------------------------------------------------------------------------

fn delete(
    cp: &mut Codeplug,
    kind: ItemKind,
    ids: &[Id],
    diags: &mut Diagnostics,
) -> Result<(), Fatal> {
    let indices = resolve(
        list(cp, kind).ok_or_else(|| items::not_editable(kind))?,
        kind,
        ids,
    )?;
    let removed = list_mut(cp, kind)?.remove(&indices);
    let gone: HashSet<&Id> = removed.iter().map(|(id, _)| id).collect();

    match kind {
        ItemKind::Channel => {
            for z in &mut cp.zones {
                strip_members(
                    &mut z.channels,
                    &gone,
                    &removed,
                    ItemKind::Zone,
                    &z.id,
                    &z.name,
                    "channels",
                    diags,
                );
            }
            for s in &mut cp.scan_lists {
                strip_members(
                    &mut s.channels,
                    &gone,
                    &removed,
                    ItemKind::ScanList,
                    &s.id,
                    &s.name,
                    "channels",
                    diags,
                );
            }
        }
        ItemKind::Talkgroup => {
            for l in &mut cp.talkgroup_lists {
                strip_members(
                    &mut l.talkgroups,
                    &gone,
                    &removed,
                    ItemKind::TalkgroupList,
                    &l.id,
                    &l.name,
                    "talkgroups",
                    diags,
                );
            }
        }
        _ => {}
    }

    // Channel fields that point at a deleted item are cleared; one summary per deleted item.
    let field = match kind {
        ItemKind::ScanList => Some(("scan_list", "scan list")),
        ItemKind::Talkgroup => Some(("talkgroup", "talkgroup")),
        ItemKind::TalkgroupList => Some(("talkgroup_list", "receive group list")),
        ItemKind::RadioId => Some(("radio_id", "radio ID")),
        _ => None,
    };
    if let Some((field, label)) = field {
        let mut users: HashMap<Id, Vec<String>> = HashMap::new();
        for ch in &mut cp.channels {
            let slot = match (&mut ch.mode, kind) {
                (_, ItemKind::ScanList) => Some(&mut ch.scan.scan_list),
                (Mode::Dmr(dmr), ItemKind::Talkgroup) => Some(&mut dmr.talkgroup),
                (Mode::Dmr(dmr), ItemKind::TalkgroupList) => Some(&mut dmr.talkgroup_list),
                (Mode::Dmr(dmr), ItemKind::RadioId) => Some(&mut dmr.radio_id),
                _ => None,
            };
            if let Some(slot) = slot
                && let Some(id) = slot.take_if(|id| gone.contains(id))
            {
                users.entry(id).or_default().push(ch.name.clone());
            }
        }
        for (id, name) in &removed {
            let Some(channels) = users.get(id) else {
                continue;
            };
            let count = channels.len();
            diags.push(
                Diagnostic::new(
                    Code::ReferencesRemoved,
                    format!(
                        "The {} \"{name}\" was used by {count} channel{} ({}); {} no longer {} a {label}.",
                        kind.noun(),
                        if count == 1 { "" } else { "s" },
                        name_list(channels),
                        if count == 1 { "it" } else { "they" },
                        if count == 1 { "has" } else { "have" },
                    ),
                )
                .item(kind, id.as_str(), name)
                .field(field)
                .help("Undo to restore the item and the references.")
                .change(name.clone(), "none"),
            );
        }
    }
    Ok(())
}

/// Removes deleted ids from a list's members and reports it.
#[allow(clippy::too_many_arguments)]
fn strip_members(
    members: &mut Vec<Id>,
    gone: &HashSet<&Id>,
    removed: &[(Id, String)],
    owner_kind: ItemKind,
    owner_id: &Id,
    owner_name: &str,
    field: &str,
    diags: &mut Diagnostics,
) {
    let before = members.len();
    let mut taken: Vec<String> = Vec::new();
    members.retain(|m| {
        let is_gone = gone.contains(m);
        if is_gone {
            let name = removed
                .iter()
                .find(|(id, _)| id == m)
                .map_or(m.as_str(), |(_, n)| n.as_str());
            taken.push(name.to_string());
        }
        !is_gone
    });
    if taken.is_empty() {
        return;
    }
    diags.push(
        Diagnostic::new(
            Code::ReferencesRemoved,
            format!(
                "Removed {} from the {} \"{owner_name}\" because {} deleted.",
                name_list(&taken),
                owner_kind.noun(),
                if taken.len() == 1 {
                    "it was"
                } else {
                    "they were"
                },
            ),
        )
        .item(owner_kind, owner_id.as_str(), owner_name)
        .field(field)
        .help("Undo to restore the items and the references.")
        .change(
            format!("{before} members"),
            format!("{} members", members.len()),
        ),
    );
}

// --- find and replace in names -----------------------------------------------------------------

/// `text` with every occurrence of `find` replaced. Without `match_case`, letters match in either
/// case. Compares one character at a time (lowercasing each on its own), so the match never
/// shifts when a letter's lowercase form has a different length.
fn replace_text(text: &str, find: &str, replace: &str, match_case: bool) -> String {
    if match_case {
        return text.replace(find, replace);
    }
    let fold = |c: char| c.to_lowercase().next().unwrap_or(c);
    let chars: Vec<char> = text.chars().collect();
    let wanted: Vec<char> = find.chars().map(fold).collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let here = chars.get(i..i + wanted.len());
        if !wanted.is_empty()
            && here.is_some_and(|h| h.iter().map(|c| fold(*c)).eq(wanted.iter().copied()))
        {
            out.push_str(replace);
            i += wanted.len();
        } else if let Some(c) = chars.get(i) {
            out.push(*c);
            i += 1;
        }
    }
    out
}

fn replace_in_names(
    cp: &mut Codeplug,
    kind: ItemKind,
    ids: &[Id],
    find: &str,
    replace: &str,
    match_case: bool,
    diags: &mut Diagnostics,
) -> Result<(), Fatal> {
    if find.is_empty() {
        return Err(
            Diagnostic::new(Code::InvalidEdit, "There is no text to find.")
                .help("Type the text to look for in the names.")
                .into(),
        );
    }
    let indices = resolve(
        list(cp, kind).ok_or_else(|| items::not_editable(kind))?,
        kind,
        ids,
    )?;
    let args = (kind, &indices[..], find, replace, match_case);
    match kind {
        ItemKind::Channel => rename_items(&mut cp.channels, args, diags),
        ItemKind::Zone => rename_items(&mut cp.zones, args, diags),
        ItemKind::ScanList => rename_items(&mut cp.scan_lists, args, diags),
        ItemKind::Talkgroup => rename_items(&mut cp.talkgroups, args, diags),
        ItemKind::TalkgroupList => rename_items(&mut cp.talkgroup_lists, args, diags),
        ItemKind::RadioId => rename_items(&mut cp.radio_ids, args, diags),
        ItemKind::Band => Err(items::not_editable(kind)),
    }
}

/// (kind, positions of the items to rename, find, replace, match_case)
type RenameArgs<'a> = (ItemKind, &'a [usize], &'a str, &'a str, bool);

fn rename_items<T: items::Item>(
    list: &mut [T],
    (kind, indices, find, replace, match_case): RenameArgs,
    diags: &mut Diagnostics,
) -> Result<(), Fatal> {
    for &i in indices {
        let Some(item) = list.get_mut(i) else {
            continue;
        };
        let old = item.name().to_string();
        let replaced = replace_text(&old, find, replace, match_case);
        if replaced == old {
            continue;
        }
        let refuse = |why: &str| {
            Fatal::from(
                Diagnostic::new(
                    Code::InvalidEdit,
                    format!(
                        "Replacing \"{find}\" with \"{replace}\" would {why} the name of the {} \"{old}\".",
                        kind.noun()
                    ),
                )
                .item(kind, item.id().as_str(), &old)
                .field("name")
                .help("Nothing was renamed. Change the replacement text, or select fewer items."),
            )
        };
        // The same rules as typing a name: trimmed, not empty, no line breaks or tabs.
        let new = replaced.trim().to_string();
        if new.is_empty() {
            return Err(refuse("leave nothing in"));
        }
        if new.chars().any(char::is_control) {
            return Err(refuse("put a line break or tab in"));
        }
        if new == old {
            continue;
        }
        item.set_name(new.clone());
        diags.push(
            Diagnostic::new(
                Code::Renamed,
                format!("Renamed the {} \"{old}\" to \"{new}\".", kind.noun()),
            )
            .item(kind, item.id().as_str(), &new)
            .field("name")
            .help("Undo restores the old names.")
            .change(old, new),
        );
    }
    Ok(())
}

// --- move and reorder --------------------------------------------------------------------------

fn move_items(cp: &mut Codeplug, kind: ItemKind, ids: &[Id], to: usize) -> Result<(), Fatal> {
    let indices = resolve(
        list(cp, kind).ok_or_else(|| items::not_editable(kind))?,
        kind,
        ids,
    )?;
    list_mut(cp, kind)?.move_block(&indices, to);
    Ok(())
}

fn reorder(cp: &mut Codeplug, kind: ItemKind, order: &[Id]) -> Result<(), Fatal> {
    let items = list(cp, kind).ok_or_else(|| items::not_editable(kind))?;
    let wrong = |message: String| {
        Fatal::from(Diagnostic::new(Code::InvalidEdit, message).help(
            "The new order must list every item exactly once; refresh the list and try again.",
        ))
    };
    if order.len() != items.count() {
        return Err(wrong(format!(
            "The new order has {} items but there are {} {}s.",
            order.len(),
            items.count(),
            kind.noun()
        )));
    }
    let mut positions: HashMap<&Id, usize> = HashMap::new();
    for (i, id) in items.ids().into_iter().enumerate() {
        positions.entry(id).or_insert(i);
    }
    let mut used = HashSet::new();
    let mut permutation = Vec::with_capacity(order.len());
    for id in order {
        let index = *positions.get(id).ok_or_else(|| unknown_id(kind, id))?;
        if !used.insert(index) {
            return Err(wrong(format!(
                "The new order lists \"{id}\" more than once."
            )));
        }
        permutation.push(index);
    }
    list_mut(cp, kind)?.permute(&permutation);
    Ok(())
}

// --- members -----------------------------------------------------------------------------------

/// The kind of item a list of `kind` contains.
fn member_kind(kind: ItemKind) -> Result<ItemKind, Fatal> {
    match kind {
        ItemKind::Zone | ItemKind::ScanList => Ok(ItemKind::Channel),
        ItemKind::TalkgroupList => Ok(ItemKind::Talkgroup),
        other => Err(Diagnostic::new(
            Code::InvalidEdit,
            format!("A {} has no members.", other.noun()),
        )
        .help("Only zones, scan lists, and talkgroup lists contain other items.")
        .into()),
    }
}

/// The member list of the zone, scan list, or talkgroup list `id`, with its display name.
fn members_mut<'a>(
    cp: &'a mut Codeplug,
    kind: ItemKind,
    id: &Id,
) -> Result<(&'a mut Vec<Id>, String), Fatal> {
    let found = match kind {
        ItemKind::Zone => cp
            .zones
            .iter_mut()
            .find(|z| &z.id == id)
            .map(|z| (&mut z.channels, z.name.clone())),
        ItemKind::ScanList => cp
            .scan_lists
            .iter_mut()
            .find(|s| &s.id == id)
            .map(|s| (&mut s.channels, s.name.clone())),
        ItemKind::TalkgroupList => cp
            .talkgroup_lists
            .iter_mut()
            .find(|l| &l.id == id)
            .map(|l| (&mut l.talkgroups, l.name.clone())),
        _ => None,
    };
    found.ok_or_else(|| unknown_id(kind, id))
}

/// Checks that every id exists as an item of the member kind of `kind`.
fn check_members(cp: &Codeplug, kind: ItemKind, members: &[Id]) -> Result<(), Fatal> {
    let member_kind = member_kind(kind)?;
    let existing: HashSet<&Id> = list(cp, member_kind)
        .map(|l| l.ids())
        .unwrap_or_default()
        .into_iter()
        .collect();
    match members.iter().find(|m| !existing.contains(m)) {
        Some(missing) => Err(unknown_id(member_kind, missing)),
        None => Ok(()),
    }
}

fn set_members(
    cp: &mut Codeplug,
    kind: ItemKind,
    id: &Id,
    members: &[Id],
    diags: &mut Diagnostics,
) -> Result<(), Fatal> {
    check_members(cp, kind, members)?;
    let (list, name) = members_mut(cp, kind, id)?;
    let mut seen = HashSet::new();
    let unique: Vec<Id> = members
        .iter()
        .filter(|m| seen.insert(*m))
        .cloned()
        .collect();
    let repeated = members.len() - unique.len();
    *list = unique;
    if repeated > 0 {
        diags.push(already_member(
            kind,
            id,
            &name,
            repeated,
            "were given more than once",
        ));
    }
    Ok(())
}

fn add_members(
    cp: &mut Codeplug,
    kind: ItemKind,
    id: &Id,
    members: &[Id],
    diags: &mut Diagnostics,
) -> Result<(), Fatal> {
    check_members(cp, kind, members)?;
    let (list, name) = members_mut(cp, kind, id)?;
    let mut present: HashSet<Id> = list.iter().cloned().collect();
    let mut skipped = 0;
    for m in members {
        if present.insert(m.clone()) {
            list.push(m.clone());
        } else {
            skipped += 1;
        }
    }
    if skipped > 0 {
        diags.push(already_member(
            kind,
            id,
            &name,
            skipped,
            "were already in it",
        ));
    }
    Ok(())
}

fn already_member(kind: ItemKind, id: &Id, name: &str, count: usize, why: &str) -> Diagnostic {
    Diagnostic::new(
        Code::AlreadyMember,
        format!(
            "{count} {} not added to the {} \"{name}\": {why}.",
            if count == 1 { "item was" } else { "items were" },
            kind.noun(),
        ),
    )
    .item(kind, id.as_str(), name)
}
