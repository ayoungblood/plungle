//! Writing the shared model as qdmr YAML (qdmr 0.15 spelling and layout).
//!
//! Like the other drivers, writing first decides which items fit the program and what they are
//! called, then renders. Elements refer to each other by id (`ch1`, `cont2`), so names need not
//! be unique. Everything plungle changes or leaves out is reported as a diagnostic.

use std::collections::HashMap;

use super::read::{
    AM_CHANNEL_KEYS, COMMON_CHANNEL_KEYS, DMR_CHANNEL_KEYS, FM_CHANNEL_KEYS, OPENGD77_DEFAULTS,
    POWER_LEVELS, SCAN_SKIP_KEYS,
};
use super::yaml::{self, Map, Node};
use super::{Dialect, OUTPUT_FILE, TimeoutStyle, VERSION};
use crate::diagnostics::{Code, Diagnostic, Diagnostics, ItemKind, Severity};
use crate::model::{CallType, Channel, Codeplug, Extras, Id, Mode, NameIndex, TxPermit};
use crate::package::FileSet;
use crate::values::{Frequency, Power, Squelch, Timeout, Timeslot, Tone};

/// RadioFoundry's timeout is a byte of 15 s steps (1-255), and it has no "never" (qdmr has).
const TOT_STEP: u32 = 15;
const TOT_MAX: u32 = 255 * TOT_STEP;
/// How many names one message lists.
const MAX_LISTED: usize = 8;

/// Top-level sections written from the model, in qdmr's order; kept sections come after them.
const RESERVED_SECTIONS: [&str; 9] = [
    "version",
    "settings",
    "radioIDs",
    "contacts",
    "groupLists",
    "channels",
    "zones",
    "scanLists",
    "radioFoundry",
];

/// Writes the codeplug as one `codeplug.yaml`.
pub fn generate(d: &Dialect, cp: &Codeplug, diags: &mut Diagnostics) -> FileSet {
    let mut writer = Writer {
        d,
        cp,
        diags,
        names: cp.names(),
    };
    let text = writer.document();
    let mut files = FileSet::new();
    files.put(OUTPUT_FILE, text.into_bytes());
    files
}

/// An item that will be written: its final name and its id in the file.
struct Planned<'a, T> {
    item: &'a T,
    name: String,
    qid: String,
}

struct Writer<'a> {
    d: &'a Dialect,
    cp: &'a Codeplug,
    diags: &'a mut Diagnostics,
    names: NameIndex,
}

/// Ids in the file by model id, for resolving references.
type Qids = HashMap<Id, String>;

fn qids<T>(planned: &[Planned<T>], id: impl Fn(&T) -> &Id) -> Qids {
    planned
        .iter()
        .map(|p| (id(p.item).clone(), p.qid.clone()))
        .collect()
}

/// An extras value (YAML text) of this driver, read back into a node.
fn stored(extras: &Extras, driver: &str, key: &str) -> Option<Node> {
    yaml::parse(extras.get(driver)?.get(key)?).ok()
}

fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn plain(text: impl Into<String>) -> Node {
    Node::Plain(text.into())
}

fn map(entries: Vec<(&str, Node)>) -> Node {
    Node::Map(Map {
        line: 0,
        entries: entries
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
    })
}

fn list_some(names: &[String]) -> String {
    let shown: Vec<String> = names
        .iter()
        .take(MAX_LISTED)
        .map(|n| format!("\"{n}\""))
        .collect();
    let more = names.len().saturating_sub(MAX_LISTED);
    if more > 0 {
        format!("{} and {more} more", shown.join(", "))
    } else {
        shown.join(", ")
    }
}

impl<'a> Writer<'a> {
    fn driver(&self) -> &'static str {
        self.d.info.id
    }

    fn stored(&self, extras: &Extras, key: &str) -> Option<Node> {
        stored(extras, self.driver(), key)
    }

    /// Extras of this driver whose key starts with `prefix`, with the prefix removed.
    fn stored_prefixed(&self, extras: &Extras, prefix: &str) -> Vec<(String, Node)> {
        let Some(own) = extras.get(self.driver()) else {
            return Vec::new();
        };
        own.iter()
            .filter_map(|(k, v)| Some((k.strip_prefix(prefix)?.to_string(), yaml::parse(v).ok()?)))
            .collect()
    }

    // --- diagnostics ---------------------------------------------------------------------------

    /// Reports items left out because the program holds at most `max` of them.
    fn over_limit(&mut self, kind: ItemKind, dropped: Vec<String>, max: usize) {
        if dropped.is_empty() {
            return;
        }
        let noun = kind.noun();
        self.diags.push(
            Diagnostic::new(
                Code::ItemDropped,
                format!(
                    "{} holds at most {max} {noun}s; the last {} were left out: {}",
                    self.d.program,
                    dropped.len(),
                    list_some(&dropped)
                ),
            )
            .help(format!(
                "Remove {noun}s you do not need, or split the codeplug into several. The first {max} (in list order) were written."
            )),
        );
    }

    /// A "value changed" warning for a channel.
    fn changed(&mut self, c: &Channel, field: &str, message: String, before: &str, after: &str) {
        self.diags.push(
            Diagnostic::new(Code::ValueChanged, message)
                .file(OUTPUT_FILE)
                .item(ItemKind::Channel, c.id.as_str(), &c.name)
                .field(field)
                .change(before, after),
        );
    }

    /// Makes a name fit: control characters replaced, an empty name filled in, cut to `max`
    /// characters. Each change is reported.
    fn fit_name(
        &mut self,
        kind: ItemKind,
        id: &Id,
        original: &str,
        max: Option<usize>,
        fallback: &str,
    ) -> String {
        let noun = kind.noun();
        let report = |code, message: String, after: &str| {
            Diagnostic::new(code, message)
                .item(kind, id.as_str(), original)
                .field("name")
                .change(original, after)
        };
        let mut name: String = original
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        if name != original {
            self.diags.push(report(
                Code::NameRenamed,
                format!("The {noun} name contains line breaks or control characters; they were replaced with spaces"),
                &name,
            ));
        }
        if name.trim().is_empty() {
            self.diags.push(report(
                Code::NameRenamed,
                format!("A {noun} has no name; it is called \"{fallback}\" in the output"),
                fallback,
            ));
            name = fallback.to_string();
        }
        if let Some(max) = max.filter(|&m| name.chars().count() > m) {
            let short: String = name.chars().take(max).collect();
            self.diags.push(
                report(
                    Code::NameTruncated,
                    format!(
                        "The {noun} name is longer than the {max} characters {} allows; it was shortened",
                        self.d.program
                    ),
                    &short,
                )
                .help(format!("Give the {noun} a shorter name to choose the wording yourself.")),
            );
            name = short;
        }
        name
    }

    fn model_name(&self, kind: ItemKind, id: &Id) -> String {
        self.names.name(kind, id).unwrap_or(id.as_str()).to_string()
    }

    // --- planning ------------------------------------------------------------------------------

    /// Keeps the first `max` items and fits their names; the rest is reported.
    fn plan<'p, T>(
        &mut self,
        kind: ItemKind,
        items: Vec<&'p T>,
        max: Option<usize>,
        name_len: Option<usize>,
        prefix: &str,
        describe: impl Fn(&T) -> (&Id, &str),
    ) -> Vec<Planned<'p, T>> {
        let keep = max.unwrap_or(usize::MAX).min(items.len());
        if let Some(max) = max {
            let dropped = items
                .iter()
                .skip(keep)
                .map(|t| describe(t).1.to_string())
                .collect();
            self.over_limit(kind, dropped, max);
        }
        let noun = capitalize(kind.noun());
        items
            .into_iter()
            .take(keep)
            .enumerate()
            .map(|(i, item)| {
                let (id, original) = describe(item);
                let fallback = format!("{noun} {}", i + 1);
                let name = self.fit_name(kind, id, original, name_len, &fallback);
                Planned {
                    item,
                    name,
                    qid: format!("{prefix}{}", i + 1),
                }
            })
            .collect()
    }

    /// The ids of a zone's or list's members that are written; missing and surplus ones are
    /// reported and left out.
    fn members(
        &mut self,
        kind: ItemKind,
        owner: (&Id, &str),
        members: &[Id],
        member_kind: ItemKind,
        qids: &Qids,
        max: Option<usize>,
    ) -> Vec<Node> {
        let mut written = Vec::new();
        let mut missing = Vec::new();
        let mut overflow = Vec::new();
        for member in members {
            match qids.get(member) {
                None => missing.push(self.model_name(member_kind, member)),
                Some(_) if max.is_some_and(|m| written.len() >= m) => {
                    overflow.push(self.model_name(member_kind, member));
                }
                Some(qid) => written.push(plain(qid)),
            }
        }
        let (noun, member_noun) = (kind.noun(), member_kind.noun());
        if !missing.is_empty() {
            self.diags.push(
                Diagnostic::new(
                    Code::ReferenceDropped,
                    format!(
                        "{} {member_noun}(s) were removed from the {noun} \"{}\" because they are not in the output: {}",
                        missing.len(),
                        owner.1,
                        list_some(&missing)
                    ),
                )
                .item(kind, owner.0.as_str(), owner.1)
                .help("They were left out of the output (see the other messages) or do not exist."),
            );
        }
        if let Some(max) = max.filter(|_| !overflow.is_empty()) {
            self.diags.push(
                Diagnostic::new(
                    Code::ReferenceDropped,
                    format!(
                        "The {noun} \"{}\" can hold {max} {member_noun}s; the last {} were removed from it: {}",
                        owner.1,
                        overflow.len(),
                        list_some(&overflow)
                    ),
                )
                .item(kind, owner.0.as_str(), owner.1)
                .help(format!("Split the {noun} into several, or remove {member_noun}s from it.")),
            );
        }
        written
    }

    /// Channels that can be written: FM and DMR (and AM, if the program has it) with a usable
    /// frequency.
    fn writable_channels(&mut self) -> Vec<&'a Channel> {
        let mut writable = Vec::new();
        for c in &self.cp.channels {
            let problem = if matches!(c.mode, Mode::Am(_)) && !self.d.am_channels {
                Some(format!(
                    "is an AM channel; {} only has FM and DMR channels",
                    self.d.program
                ))
            } else if c.rx_frequency.hz() == 0 || (c.tx_frequency.hz() == 0 && !c.rx_only) {
                Some("has no receive or transmit frequency".to_string())
            } else {
                None
            };
            match problem {
                Some(problem) => self.diags.push(
                    Diagnostic::new(
                        Code::ItemDropped,
                        format!("Channel \"{}\" {problem}, so it was left out", c.name),
                    )
                    .file(OUTPUT_FILE)
                    .item(ItemKind::Channel, c.id.as_str(), &c.name)
                    .help("Keep AM channels in a codeplug for a radio that supports AM, and check the frequencies in the source codeplug."),
                ),
                None => writable.push(c),
            }
        }
        writable
    }

    /// The id each written channel gets: the id it had in the file it was read from, if that is
    /// unique (blocks like `radioFoundry` name channels by it), else `ch<N>`.
    fn channel_ids(&self, channels: &[&Channel]) -> Vec<String> {
        let mut used: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut ids: Vec<Option<String>> = channels
            .iter()
            .map(|c| {
                let id = self.stored(&c.extras, "id")?.scalar()?.to_string();
                (!id.is_empty() && used.insert(id.clone())).then_some(id)
            })
            .collect();
        let mut next = 1u32;
        ids.iter_mut()
            .map(|slot| match slot.take() {
                Some(id) => id,
                None => loop {
                    let candidate = format!("ch{next}");
                    next += 1;
                    if used.insert(candidate.clone()) {
                        break candidate;
                    }
                },
            })
            .collect()
    }

    // --- the document --------------------------------------------------------------------------

    /// Reports kept data (YAML text in extras) that cannot be read back, e.g. after a hand edit.
    fn check_extras(&mut self) {
        let cp = self.cp;
        let all: Vec<&Extras> = std::iter::once(&cp.extras)
            .chain(cp.channels.iter().map(|c| &c.extras))
            .chain(cp.talkgroups.iter().map(|t| &t.extras))
            .chain(cp.scan_lists.iter().map(|s| &s.extras))
            .collect();
        let bad: Vec<String> = all
            .iter()
            .filter_map(|e| e.get(self.driver()))
            .flat_map(|values| values.iter())
            .filter(|(_, text)| yaml::parse(text).is_err())
            .map(|(key, _)| key.clone())
            .collect();
        if !bad.is_empty() {
            self.diags.push(
                Diagnostic::new(
                    Code::DataNotWritten,
                    format!(
                        "{} driver-specific setting(s) are not valid YAML text and were not written: {}",
                        bad.len(),
                        list_some(&bad)
                    ),
                )
                .help("They were probably edited by hand in the plungle JSON file."),
            );
        }
    }

    fn document(&mut self) -> String {
        let cp = self.cp;
        self.check_extras();
        let radio_ids = self.plan(
            ItemKind::RadioId,
            cp.radio_ids.iter().collect(),
            None,
            self.d.info.limits.radio_id_name_len,
            "id",
            |r| (&r.id, &r.name),
        );
        let radio_qids = qids(&radio_ids, |r| &r.id);
        let contacts = self.plan(
            ItemKind::Talkgroup,
            cp.talkgroups.iter().collect(),
            self.d.info.limits.talkgroups,
            self.d.info.limits.talkgroup_name_len,
            "cont",
            |t| (&t.id, &t.name),
        );
        let contact_qids = qids(&contacts, |t| &t.id);
        let lists = self.plan(
            ItemKind::TalkgroupList,
            cp.talkgroup_lists.iter().collect(),
            self.d.info.limits.talkgroup_lists,
            self.d.info.limits.talkgroup_list_name_len,
            "grp",
            |l| (&l.id, &l.name),
        );
        let list_qids = qids(&lists, |l| &l.id);
        let scan_lists = self.plan(
            ItemKind::ScanList,
            cp.scan_lists.iter().collect(),
            None,
            None,
            "scan",
            |s| (&s.id, &s.name),
        );
        let scan_qids = qids(&scan_lists, |s| &s.id);

        let writable = self.writable_channels();
        let limit = self.d.info.limits.channels.unwrap_or(usize::MAX);
        if writable.len() > limit {
            let dropped = writable
                .iter()
                .skip(limit)
                .map(|c| c.name.clone())
                .collect();
            self.over_limit(ItemKind::Channel, dropped, limit);
        }
        let writable: Vec<&Channel> = writable.into_iter().take(limit).collect();
        let channel_ids = self.channel_ids(&writable);
        let channels: Vec<Planned<Channel>> = writable
            .into_iter()
            .zip(channel_ids)
            .enumerate()
            .map(|(i, (item, qid))| {
                let fallback = format!("Channel {}", i + 1);
                let name = self.fit_name(
                    ItemKind::Channel,
                    &item.id,
                    &item.name,
                    self.d.info.limits.channel_name_len,
                    &fallback,
                );
                Planned { item, name, qid }
            })
            .collect();
        let channel_qids = qids(&channels, |c| &c.id);
        let zones = self.plan(
            ItemKind::Zone,
            cp.zones.iter().collect(),
            self.d.info.limits.zones,
            self.d.info.limits.zone_name_len,
            "zone",
            |z| (&z.id, &z.name),
        );

        let refs = Refs {
            radio: &radio_qids,
            default_radio: cp.radio_ids.first().map(|r| &r.id),
            contacts: &contact_qids,
            lists: &list_qids,
            scan: &scan_qids,
        };
        let mut out = format!("---\nversion: {VERSION}\n");
        self.settings(&radio_ids, &mut out);
        out.push_str(&section(
            "radioIDs",
            radio_ids.iter().map(|r| self.radio_id(r)).collect(),
        ));
        let mut contact_lines: Vec<String> = contacts.iter().map(|t| self.contact(t)).collect();
        contact_lines.extend(self.dtmf_contacts(contacts.len()));
        out.push_str(&section("contacts", contact_lines));
        let group_lines = lists
            .iter()
            .map(|l| self.group_list(l, &contact_qids))
            .collect();
        out.push_str(&section("groupLists", group_lines));
        let channel_lines = channels.iter().map(|c| self.channel(c, &refs)).collect();
        out.push_str(&section("channels", channel_lines));
        let zone_lines = zones.iter().map(|z| self.zone(z, &channel_qids)).collect();
        out.push_str(&section("zones", zone_lines));
        if !scan_lists.is_empty() {
            let scan_lines = scan_lists
                .iter()
                .map(|s| self.scan_list(s, &channel_qids))
                .collect();
            out.push_str(&section("scanLists", scan_lines));
        }
        self.report_ignored();
        self.kept_sections(&mut out);
        out.push_str("...\n");
        out
    }

    /// `settings`: the default radio ID (the radio's own, the first one) and kept settings.
    fn settings(&self, radio_ids: &[Planned<crate::model::RadioId>], out: &mut String) {
        let mut entries = Vec::new();
        if let Some(first) = radio_ids.first() {
            entries.push(("defaultID".to_string(), plain(&first.qid)));
        }
        entries.extend(self.stored_prefixed(&self.cp.extras, "settings."));
        yaml::write_entry(out, 0, "settings", &Node::Map(Map { line: 0, entries }));
    }

    /// Sections kept from an earlier read, after the ones plungle writes; `radioFoundry` last.
    fn kept_sections(&self, out: &mut String) {
        let mut kept: Vec<(String, Node)> = self
            .stored_prefixed(&self.cp.extras, "")
            .into_iter()
            .filter(|(k, _)| !RESERVED_SECTIONS.contains(&k.as_str()) && !k.contains('.'))
            .collect();
        kept.extend(
            self.stored(&self.cp.extras, "radioFoundry")
                .map(|n| ("radioFoundry".to_string(), n)),
        );
        for (key, node) in kept {
            yaml::write_entry(out, 0, &yaml::quote(&key), &node);
        }
    }

    fn radio_id(&self, r: &Planned<crate::model::RadioId>) -> String {
        let element = map(vec![
            ("id", plain(&r.qid)),
            ("name", Node::Text(r.name.clone())),
            ("number", plain(r.item.number.to_string())),
        ]);
        format!("  - dmr: {}\n", element.flow())
    }

    /// OpenGD77 extension keys: the given ones first, then kept keys not among them. Unless the
    /// dialect always writes the block, there is none when it would only hold default values
    /// (kept keys are never defaults, the reader leaves those out).
    fn opengd77_block(
        &self,
        extras: &Extras,
        first: Vec<(&str, Node)>,
        defaults: &[(&str, &str)],
    ) -> Option<Node> {
        let always = self.d.always_opengd77_block;
        let mut entries: Vec<(&str, Node)> = Vec::new();
        for (key, node) in first {
            if always || node != plain("false") {
                entries.push((key, node));
            }
        }
        for (key, default) in defaults {
            let kept = self.stored(extras, &format!("openGD77.{key}"));
            if always || kept.is_some() {
                let node = kept
                    .or_else(|| yaml::parse(default).ok())
                    .unwrap_or(Node::Null);
                entries.push((*key, node));
            }
        }
        let mut node = map(entries);
        if let Node::Map(m) = &mut node {
            for (key, value) in self.stored_prefixed(extras, "openGD77.") {
                if !m.entries.iter().any(|(k, _)| *k == key) {
                    m.entries.push((key, value));
                }
            }
            if m.entries.is_empty() {
                return None;
            }
        }
        Some(node)
    }

    fn contact(&self, t: &Planned<crate::model::Talkgroup>) -> String {
        let call_type = match t.item.call_type {
            CallType::Group => "GroupCall",
            CallType::Private => "PrivateCall",
            CallType::AllCall => "AllCall",
        };
        let mut element = map(vec![
            ("id", plain(&t.qid)),
            ("name", Node::Text(t.name.clone())),
            ("ring", plain(t.item.alert.to_string())),
            ("type", plain(call_type)),
            ("number", plain(t.item.number.to_string())),
        ]);
        if let Node::Map(m) = &mut element {
            let block = self.opengd77_block(
                &t.item.extras,
                Vec::new(),
                &super::read::CONTACT_OPENGD77_DEFAULTS,
            );
            m.entries.extend(block.map(|b| ("openGD77".to_string(), b)));
            let known = ["id", "name", "type", "number", "ring"];
            for (key, value) in self.stored_prefixed(&t.item.extras, "") {
                if !key.contains('.') && !known.contains(&key.as_str()) {
                    m.entries.push((key, value));
                }
            }
        }
        format!("  - dmr: {}\n", element.flow())
    }

    /// DTMF contacts kept from an earlier read, numbered after the other contacts.
    fn dtmf_contacts(&self, written: usize) -> Vec<String> {
        let Some(Node::Seq(items)) = self.stored(&self.cp.extras, "contacts.dtmf") else {
            return Vec::new();
        };
        items
            .into_iter()
            .filter_map(|item| match item {
                Node::Map(m) => Some(m),
                _ => None,
            })
            .enumerate()
            .map(|(i, mut m)| {
                m.entries.insert(
                    0,
                    ("id".to_string(), plain(format!("cont{}", written + i + 1))),
                );
                format!("  - dtmf: {}\n", Node::Map(m).flow())
            })
            .collect()
    }

    fn group_list(&mut self, l: &Planned<crate::model::TalkgroupList>, contacts: &Qids) -> String {
        let members = self.members(
            ItemKind::TalkgroupList,
            (&l.item.id, &l.item.name),
            &l.item.talkgroups,
            ItemKind::Talkgroup,
            contacts,
            self.d.info.limits.talkgroups_per_list,
        );
        let element = map(vec![
            ("id", plain(&l.qid)),
            ("name", Node::Text(l.name.clone())),
            ("contacts", Node::Seq(members)),
        ]);
        format!("  - {}\n", element.flow())
    }

    fn zone(&mut self, z: &Planned<crate::model::Zone>, channels: &Qids) -> String {
        let members = self.members(
            ItemKind::Zone,
            (&z.item.id, &z.item.name),
            &z.item.channels,
            ItemKind::Channel,
            channels,
            self.d.info.limits.channels_per_zone,
        );
        // qdmr zones have two lists; plungle's have one, so B stays empty.
        let element = map(vec![
            ("id", plain(&z.qid)),
            ("name", Node::Text(z.name.clone())),
            ("A", Node::Seq(members)),
            ("B", Node::Seq(Vec::new())),
        ]);
        format!("  - {}\n", element.flow())
    }

    fn scan_list(&mut self, s: &Planned<crate::model::ScanList>, channels: &Qids) -> String {
        let members = self.members(
            ItemKind::ScanList,
            (&s.item.id, &s.item.name),
            &s.item.channels,
            ItemKind::Channel,
            channels,
            None,
        );
        let mut element = map(vec![
            ("id", plain(&s.qid)),
            ("name", Node::Text(s.name.clone())),
            ("channels", Node::Seq(members)),
        ]);
        if let Node::Map(m) = &mut element {
            for (key, value) in self.stored_prefixed(&s.item.extras, "") {
                if !m.entries.iter().any(|(k, _)| *k == key) {
                    m.entries.push((key, value));
                }
            }
        }
        format!("  - {}\n", element.flow())
    }

    /// What the program ignores, reported once for the whole codeplug.
    fn report_ignored(&mut self) {
        let program = self.d.program;
        if self.d.ignores_scan_lists && !self.cp.scan_lists.is_empty() {
            self.diags.push(
                Diagnostic::new(
                    Code::DataNotWritten,
                    format!(
                        "{program} ignores scan lists: the {} scan list(s) are in the file for qdmr, but will not reach the radio through the editor",
                        self.cp.scan_lists.len()
                    ),
                )
                .help("Set up scanning on the radio, or use qdmr (dmrconf) to write the file to the radio."),
            );
        }
        if self.d.ignores_admit {
            let limited: Vec<String> = self
                .cp
                .channels
                .iter()
                .filter(|c| c.tx_permit != TxPermit::Always)
                .map(|c| c.name.clone())
                .collect();
            if !limited.is_empty() {
                self.diags.push(
                    Diagnostic::new(
                        Code::ValueChanged,
                        format!(
                            "{program} ignores the TX admit setting (busy lock, color code check); {} channel(s) will transmit whenever you press PTT: {}",
                            limited.len(),
                            list_some(&limited)
                        ),
                    )
                    .help("The setting is written to the file for qdmr. Check these channels on the radio before transmitting."),
                );
            }
        }
    }

    // --- channels ------------------------------------------------------------------------------

    fn channel(&mut self, p: &Planned<Channel>, refs: &Refs) -> String {
        let c = p.item;
        let extras = &c.extras;
        let mut entries: Vec<(&str, Node)> =
            vec![("id", plain(&p.qid)), ("name", Node::Text(p.name.clone()))];
        // A receive-only channel's TX frequency is never used; if it is blank, the RX one is.
        let tx = if c.rx_only && c.tx_frequency.hz() == 0 {
            self.changed(
                c,
                "tx_frequency",
                "This receive-only channel has no transmit frequency; the receive frequency is written instead".to_string(),
                &c.tx_frequency.to_string(),
                &c.rx_frequency.to_string(),
            );
            c.rx_frequency
        } else {
            c.tx_frequency
        };
        self.report_unstorable(c, tx);
        entries.push((
            "rxFrequency",
            self.frequency(c, "rx_frequency", c.rx_frequency),
        ));
        // qdmr's own AM example writes `~` for the transmit frequency of receive-only channels.
        let tx_node = if matches!(c.mode, Mode::Am(_)) && c.rx_only && tx == c.rx_frequency {
            Node::Null
        } else {
            self.frequency(c, "tx_frequency", tx)
        };
        entries.push(("txFrequency", tx_node));
        entries.push(("rxOnly", plain(c.rx_only.to_string())));
        if let Some(list) = c.scan.scan_list.as_ref() {
            match refs.scan.get(list) {
                Some(qid) => entries.push((self.d.scan_list_key, plain(qid))),
                None => self.reference_dropped(
                    c,
                    "scan list",
                    &self.model_name(ItemKind::ScanList, list),
                ),
            }
        }
        // The notes show no `admit` on `am:` channels. It is written when it restricts
        // transmitting, because leaving a restriction out would loosen the channel.
        if !matches!(c.mode, Mode::Am(_)) || c.tx_permit != TxPermit::Always {
            entries.push(("admit", plain(self.admit(c))));
        }

        match &c.mode {
            Mode::Dmr(dmr) => {
                entries.push(("colorCode", plain(dmr.color_code.value().to_string())));
                entries.push((
                    "timeSlot",
                    plain(if dmr.timeslot == Timeslot::One {
                        "TS1"
                    } else {
                        "TS2"
                    }),
                ));
                entries.push(("radioId", self.radio_id_ref(c, dmr.radio_id.as_ref(), refs)));
                if let Some(list) = dmr.talkgroup_list.as_ref() {
                    match refs.lists.get(list) {
                        Some(qid) => entries.push(("groupList", plain(qid))),
                        None => self.reference_dropped(
                            c,
                            "talkgroup list",
                            &self.model_name(ItemKind::TalkgroupList, list),
                        ),
                    }
                }
                if let Some(talkgroup) = dmr.talkgroup.as_ref() {
                    match refs.contacts.get(talkgroup) {
                        Some(qid) => entries.push(("contact", plain(qid))),
                        None => self.reference_dropped(
                            c,
                            "talkgroup",
                            &self.model_name(ItemKind::Talkgroup, talkgroup),
                        ),
                    }
                }
            }
            Mode::Fm(fm) => {
                entries.push(("bandwidth", plain(self.bandwidth(c, fm.bandwidth))));
                for (key, tone) in [("rxTone", fm.rx_tone), ("txTone", fm.tx_tone)] {
                    if let Some(node) = tone.map(tone_node) {
                        entries.push((key, node));
                    }
                }
                entries.push(("squelch", self.squelch(c, fm.squelch)));
            }
            // Unverified against qdmr: only the keys qdmr's own AM example (an air band
            // codeplug, 0.14.0) and the common channel keys are written.
            Mode::Am(am) => entries.push(("squelch", self.squelch(c, am.squelch))),
        }
        entries.push(("power", self.power(c)));
        entries.push(("timeout", self.timeout(c)));
        entries.push(("vox", self.stored(extras, "vox").unwrap_or(Node::Default)));
        let skips = vec![
            (SCAN_SKIP_KEYS[0], plain(c.scan.skip_zone.to_string())),
            (SCAN_SKIP_KEYS[1], plain(c.scan.skip_all.to_string())),
        ];
        if let Some(block) = self.opengd77_block(extras, skips, &OPENGD77_DEFAULTS) {
            entries.push(("openGD77", block));
        }

        // Everything else kept from the file this channel was read from.
        let modeled: [&[&str]; 4] = [
            &COMMON_CHANNEL_KEYS,
            &DMR_CHANNEL_KEYS,
            &FM_CHANNEL_KEYS,
            &AM_CHANNEL_KEYS,
        ];
        let mut element = map(entries);
        if let Node::Map(m) = &mut element {
            for (key, value) in self.stored_prefixed(extras, "") {
                let reserved = key == "vox"
                    || key.contains('.')
                    || modeled.iter().any(|ks| ks.contains(&key.as_str()));
                if !reserved {
                    m.entries.push((key, value));
                }
            }
        }
        let kind = match c.mode {
            Mode::Dmr(_) => "dmr",
            Mode::Fm(_) => "fm",
            Mode::Am(_) => "am",
        };
        let mut out = format!("  - {kind}:\n");
        element.write_block(6, &mut out);
        out
    }

    fn reference_dropped(&mut self, c: &Channel, noun: &str, target: &str) {
        self.diags.push(
            Diagnostic::new(
                Code::ReferenceDropped,
                format!(
                    "Channel \"{}\" no longer refers to the {noun} \"{target}\" because it is not in the output",
                    c.name
                ),
            )
            .file(OUTPUT_FILE)
            .item(ItemKind::Channel, c.id.as_str(), &c.name)
            .change(target, "none"),
        );
    }

    /// `radioId`: the radio's own ID (the first) is `!default`; another one is its element.
    fn radio_id_ref(&mut self, c: &Channel, id: Option<&Id>, refs: &Refs) -> Node {
        let Some(id) = id.filter(|id| Some(*id) != refs.default_radio) else {
            return Node::Default;
        };
        match refs.radio.get(id) {
            Some(qid) => plain(qid),
            None => {
                self.reference_dropped(c, "radio ID", &self.model_name(ItemKind::RadioId, id));
                Node::Default
            }
        }
    }

    /// qdmr's TX admit criterion; combinations qdmr has no word for become "Free".
    fn admit(&mut self, c: &Channel) -> &'static str {
        let dmr = matches!(c.mode, Mode::Dmr(_));
        match (c.tx_permit, dmr) {
            (TxPermit::Always, _) => "Always",
            (TxPermit::ChannelFree, _) => "Free",
            (TxPermit::DifferentTone, false) => "Tone",
            (TxPermit::SameColorCode, true) => "ColorCode",
            (other, _) => {
                self.changed(
                    c,
                    "tx_permit",
                    "qdmr has no such TX admit setting for this kind of channel; \"transmit only on a free channel\" is written".to_string(),
                    permit_words(other),
                    "channel free",
                );
                "Free"
            }
        }
    }

    /// Warns about a channel whose frequency the program cannot store. The channel is still
    /// written (it may be wanted there, and the program points it out), unlike a channel with no
    /// frequency at all.
    fn report_unstorable(&mut self, c: &Channel, tx: Frequency) {
        let Some(max) = self.d.max_frequency else {
            return;
        };
        let (field, f) = if c.rx_frequency > max {
            ("rx_frequency", c.rx_frequency)
        } else if tx > max {
            ("tx_frequency", tx)
        } else {
            return;
        };
        let mut d = Diagnostic::new(
            Code::FrequencyUnsupported,
            format!(
                "The channel \"{}\" uses {f}, but {} cannot store frequencies above {max}: it will show the channel as an error and not save or write the codeplug until you change or delete it",
                c.name, self.d.program
            ),
        )
        .file(OUTPUT_FILE)
        .item(ItemKind::Channel, c.id.as_str(), &c.name)
        .field(field)
        .help("The channel was written anyway. Delete it there, or keep it in a codeplug for a radio that covers this band.");
        d.severity = Severity::Warning;
        self.diags.push(d);
    }

    /// Frequencies on the 10 Hz grid, in MHz without trailing zeros; others are rounded.
    fn frequency(&mut self, c: &Channel, field: &str, f: Frequency) -> Node {
        let rounded = Frequency::from_hz(f.hz().saturating_add(5) / 10 * 10);
        if rounded != f {
            self.changed(
                c,
                field,
                format!("{f} has more precision than qdmr YAML (10 Hz steps); it was rounded"),
                &f.to_string(),
                &rounded.to_string(),
            );
        }
        plain(rounded.to_string())
    }

    fn bandwidth(&mut self, c: &Channel, bandwidth: Frequency) -> &'static str {
        let (word, used) = if bandwidth >= crate::model::FmSettings::WIDE {
            ("Wide", crate::model::FmSettings::WIDE)
        } else {
            ("Narrow", crate::model::FmSettings::NARROW)
        };
        if bandwidth != used {
            self.changed(
                c,
                "bandwidth",
                format!(
                    "qdmr only has 12.5 kHz (Narrow) and 25 kHz (Wide) channels; {word} is used"
                ),
                &bandwidth.to_string(),
                &used.to_string(),
            );
        }
        word
    }

    /// A level from 0 or 1 to 10, rounded to the nearest. RadioFoundry reads 0 as "default", so
    /// a squelch of 0 % (always open) is written there as the lowest level, 1, and reported;
    /// qdmr's 0 is open squelch.
    fn squelch(&mut self, c: &Channel, squelch: Squelch) -> Node {
        let Squelch::Percent(percent) = squelch else {
            return Node::Default;
        };
        let lowest = if self.d.squelch_zero_is_open { 0 } else { 1 };
        let level = ((u16::from(percent) + 5) / 10).clamp(lowest, 10);
        if u16::from(percent) != level * 10 {
            let reason = if percent == 0 {
                format!("{} reads level 0 as \"default\"", self.d.program)
            } else {
                "qdmr has levels in steps of 10%".to_string()
            };
            self.changed(
                c,
                "squelch",
                format!(
                    "Squelch {percent}% cannot be written: {reason}; level {level} ({}%) is used",
                    level * 10
                ),
                &format!("{percent}%"),
                &format!("{}%", level * 10),
            );
        }
        plain(level.to_string())
    }

    /// The levels are names with no fixed wattage (it depends on the radio). A level kept from a
    /// read is written back. A power in watts picks the highest level whose wattage does not
    /// exceed it, using the RadioFoundry editor's own estimates (its CHIRP export: Min 1 W, Low
    /// 2 W, Mid 5 W, High and Max 10 W), so the radio should not transmit more than requested.
    /// Max is never chosen: it is not estimated higher than High.
    fn power(&mut self, c: &Channel) -> Node {
        let Power::Milliwatts(mw) = c.power else {
            let kept = self.stored(&c.extras, "power");
            return match kept.as_ref().and_then(Node::scalar) {
                Some(level) if POWER_LEVELS.contains(&level) => plain(level),
                _ => Node::Default,
            };
        };
        let level = match mw {
            0..2000 => "Min",
            2000..5000 => "Low",
            5000..10_000 => "Mid",
            _ => "High",
        };
        let requested = Power::Milliwatts(mw);
        let message = if mw < 1000 {
            format!(
                "Power {requested} was written as \"Min\", the lowest level, which the RadioFoundry editor estimates at 1 W: more than requested"
            )
        } else {
            format!(
                "Power {requested} was written as \"{level}\", the highest level that should not exceed it (the file has no wattages; the RadioFoundry editor estimates Min 1 W, Low 2 W, Mid 5 W, High 10 W, but the real power depends on the radio)"
            )
        };
        self.changed(c, "power", message, &requested.to_string(), level);
        plain(level)
    }

    /// The transmit timeout; see [`TimeoutStyle`] for what each program can store.
    fn timeout(&mut self, c: &Channel) -> Node {
        let seconds = match (c.tx_timeout, self.d.timeouts) {
            (Timeout::Default, _) => return Node::Default,
            (Timeout::Off | Timeout::Seconds(0), TimeoutStyle::Seconds) => return plain("0"),
            (Timeout::Seconds(s), TimeoutStyle::Seconds) => return plain(s.to_string()),
            (Timeout::Off | Timeout::Seconds(0), TimeoutStyle::Steps15) => {
                self.changed(
                    c,
                    "tx_timeout",
                    format!(
                        "{} has no \"no timeout\" setting; the radio's default timeout is used",
                        self.d.program
                    ),
                    "off",
                    "default",
                );
                return Node::Default;
            }
            (Timeout::Seconds(s), TimeoutStyle::Steps15) => s,
        };
        // Steps of 15 s, rounded down (shorter is safer), at least 15 s.
        let stepped = (seconds / TOT_STEP * TOT_STEP).clamp(TOT_STEP, TOT_MAX);
        if stepped != seconds {
            self.changed(
                c,
                "tx_timeout",
                format!("The transmit timeout of {seconds} s cannot be used: timeouts are in steps of {TOT_STEP} s from {TOT_STEP} s to {TOT_MAX} s; {stepped} s is used"),
                &format!("{seconds} s"),
                &format!("{stepped} s"),
            );
        }
        plain(if stepped.is_multiple_of(60) {
            format!("{} min", stepped / 60)
        } else {
            format!("{stepped} s")
        })
    }
}

/// Where a channel's references point in the output.
struct Refs<'a> {
    radio: &'a Qids,
    default_radio: Option<&'a Id>,
    contacts: &'a Qids,
    lists: &'a Qids,
    scan: &'a Qids,
}

fn tone_node(tone: Tone) -> Node {
    match tone {
        Tone::Ctcss(t) => {
            let hz = t.format_hz();
            let hz = hz.strip_suffix(".0").unwrap_or(&hz);
            map(vec![("ctcss", plain(format!("{hz} Hz")))])
        }
        Tone::Dcs(code) => {
            let digits = code.octal();
            let digits = digits.trim_start_matches('0');
            let sign = if code.polarity() == crate::values::DcsPolarity::Inverted {
                "-"
            } else {
                ""
            };
            map(vec![(
                "dcs",
                plain(format!(
                    "{sign}{}",
                    if digits.is_empty() { "0" } else { digits }
                )),
            )])
        }
    }
}

fn permit_words(permit: TxPermit) -> &'static str {
    match permit {
        TxPermit::Always => "always",
        TxPermit::ChannelFree => "channel free",
        TxPermit::DifferentTone => "different tone",
        TxPermit::SameColorCode => "same color code",
        TxPermit::DifferentColorCode => "different color code",
    }
}

/// A top-level section: `key: []`, or the key followed by the items (each already a full line).
fn section(key: &str, items: Vec<String>) -> String {
    if items.is_empty() {
        return format!("{key}: []\n");
    }
    format!("{key}:\n{}", items.concat())
}
