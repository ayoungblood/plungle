//! Reading a decrypted MOTOTRBO CPS 16 codeplug into the model, keeping what the model does
//! not hold (see `records.rs`).

use std::collections::{BTreeMap, HashMap};

use roxmltree::{Document, Node};

use super::records::{self, Defaults, ListKind, ListOut, RX_LISTS, SCAN_LISTS, ZONES};
use super::write::{self, Refs};
use super::xml::{self, List, Rec};
use super::{
    ANALOG, APP_PARTITION, CHANNEL, CONTACT, DIGITAL, DRIVER_ID, LOW_POWER, RADIO_CONFIG,
    VERIFIED_VERSIONS, high_power, parse_xml, replace_noncharacters,
};
use crate::diagnostics::{Code, Diagnostic, Diagnostics, Fatal, ItemKind};
use crate::model::{
    CallType, Channel, ChannelScan, Codeplug, DmrSettings, Extras, FmSettings, Id, IdAllocator,
    Mode, Provenance, RadioId, ScanList, Talkgroup, TalkgroupList, TxPermit, Zone,
};
use crate::values::{
    ColorCode, CtcssTone, DcsCode, DcsPolarity, DmrNumber, Frequency, Squelch, Timeout, Timeslot,
    Tone,
};

/// Codeplug extras: the document without the records plungle models.
pub const KEY_DOCUMENT: &str = "document";
/// Codeplug extras: how many zones come before the Channel Pool.
pub const KEY_POOL_POSITION: &str = "channel pool position";
/// Item extras: the record's identifier, and (lists) the identifiers of its members.
pub const KEY_LIST_ID: &str = "ListID";
pub const KEY_LIST_LET_ID: &str = "ListLetID";
pub const KEY_MEMBER_IDS: &str = "ListLetIDs";
/// Channel extras: the personality type (`CP_PERSTYPE`) the kept differences belong to.
pub const KEY_TYPE: &str = "type";

/// Reads a decrypted codeplug (the whole text of the file).
pub fn read(text: &str, file: &str, diags: &mut Diagnostics) -> Result<Codeplug, Fatal> {
    let xml = replace_noncharacters(text);
    let doc = parse_xml(&xml).map_err(|e| {
        Diagnostic::new(
            Code::WrongFormat,
            format!("{file} is not a readable XML document: {e}"),
        )
        .file(file)
        .line(u64::from(e.pos().row))
        .help("Decrypt the .ctb file again; the XML may be incomplete.")
    })?;
    let mut reader = Reader {
        doc: &doc,
        src: text,
        file,
        diags,
        sources: Vec::new(),
        pool: None,
    };
    reader.read()
}

/// The elements of one record (a channel, contact, list header or member), by name. Values of
/// a record are its child elements; an element that occurs twice keeps the first.
struct Record<'a, 'input> {
    node: Node<'a, 'input>,
    fields: HashMap<&'a str, Node<'a, 'input>>,
}

impl<'a, 'input> Record<'a, 'input> {
    fn new(node: Node<'a, 'input>) -> Self {
        let mut fields = HashMap::new();
        for child in node.children().filter(Node::is_element) {
            fields.entry(child.tag_name().name()).or_insert(child);
        }
        Record { node, fields }
    }

    /// The trimmed text of an element; `None` when the element is missing.
    fn text(&self, name: &str) -> Option<&'a str> {
        self.fields
            .get(name)
            .map(|n| n.text().unwrap_or_default().trim())
    }

    /// A record identifier attribute (`ListID`, `ListLetID`).
    fn id(&self, attribute: &str) -> Option<u32> {
        self.node.attribute(attribute)?.trim().parse().ok()
    }

    /// A reference: the kind of record (`<name>TYPE`) and its identifier (`<name>ID`), or `None`
    /// for "no reference" (`NONE`, missing, or not applicable on this radio). Some references
    /// (`CP_SCNROAMLISTIT`) have no `TYPE` and `ID` elements: then the `TypeID` attribute and
    /// the text of `<name>` are used.
    fn reference(&self, name: &str) -> Option<(&'a str, u32)> {
        if !self.applies(name) {
            return None;
        }
        let (kind, id) = match self.text(&format!("{name}TYPE")) {
            Some(kind) => (kind, self.text(&format!("{name}ID"))?),
            None => (
                self.fields.get(name)?.attribute("TypeID")?,
                self.text(name)?,
            ),
        };
        if kind == "NONE" {
            return None;
        }
        Some((kind, id.parse().ok()?))
    }

    /// Whether an element is not `NA` (not available on this radio).
    fn applies(&self, name: &str) -> bool {
        self.fields
            .get(name)
            .is_some_and(|n| n.attribute("Applicable") != Some("NA"))
    }
}

/// One channel record before references are resolved.
struct RawChannel<'a, 'input> {
    record: Record<'a, 'input>,
    list_id: u32,
    id: Id,
}

/// The record an item was read from.
struct Source<'d, 'input> {
    kind: ItemKind,
    id: Id,
    node: Node<'d, 'input>,
    /// `ListID` (`ListLetID` for contacts).
    cps_id: u32,
    /// Lists: whether every member was read.
    complete: bool,
}

struct Reader<'d, 'input, 'x> {
    doc: &'d Document<'input>,
    /// The original text (`doc` was parsed from a copy with the same byte positions).
    src: &'x str,
    file: &'x str,
    diags: &'x mut Diagnostics,
    sources: Vec<Source<'d, 'input>>,
    /// The Channel Pool, and how many zones come before it.
    pool: Option<(Node<'d, 'input>, usize)>,
}

impl<'d, 'input> Reader<'d, 'input, '_> {
    fn read(&mut self) -> Result<Codeplug, Fatal> {
        let root = self.doc.root_element();
        if !root.has_tag_name("LTD_CODEPLUG") {
            return Err(Diagnostic::new(
                Code::WrongFormat,
                format!(
                    "{} is not a MOTOTRBO codeplug (its root element is <{}>)",
                    self.file,
                    root.tag_name().name()
                ),
            )
            .file(self.file)
            .into());
        }
        let version = root.attribute("VERSION").unwrap_or("(none)");
        if !VERIFIED_VERSIONS.contains(&version) {
            let d = self
                .diag(
                    Code::UnsupportedFeature,
                    root,
                    format!(
                        "Codeplug version {version} has not been checked with plungle (checked: \
                         {}); values may be read wrongly",
                        VERIFIED_VERSIONS.join(", ")
                    ),
                )
                .help("Check the result carefully, and send the file to plungle's developers.");
            self.diags.push(d);
        }
        let Some(app) = root.children().find(|n| n.has_tag_name(APP_PARTITION)) else {
            return Err(Diagnostic::new(
                Code::WrongFormat,
                format!(
                    "{} has no {APP_PARTITION} (no channels or lists)",
                    self.file
                ),
            )
            .file(self.file)
            .into());
        };

        let mut codeplug = Codeplug {
            plungle_format: crate::model::FORMAT_VERSION,
            source: Some(DRIVER_ID.to_string()),
            channels: Vec::new(),
            zones: Vec::new(),
            scan_lists: Vec::new(),
            talkgroups: Vec::new(),
            talkgroup_lists: Vec::new(),
            radio_ids: Vec::new(),
            extras: Extras::new(),
        };
        codeplug.radio_ids = self.read_radio_id(app);
        let (talkgroups, contact_ids) = self.read_contacts(app);
        codeplug.talkgroups = talkgroups;
        let (lists, list_ids) = self.read_rx_lists(app, &contact_ids);
        codeplug.talkgroup_lists = lists;

        // Channels and scan lists refer to each other: allocate channel ids first, then read
        // scan lists, then the channels' settings.
        let raw = self.collect_channels(app);
        let channel_ids: HashMap<u32, Id> = raw.iter().map(|c| (c.list_id, c.id.clone())).collect();
        let (scan_lists, scan_ids) = self.read_scan_lists(app, &channel_ids);
        codeplug.scan_lists = scan_lists;
        let refs = IdMaps {
            contacts: &contact_ids,
            rx_lists: &list_ids,
            scan_lists: &scan_ids,
        };
        codeplug.channels = raw
            .iter()
            .filter_map(|c| self.read_channel(c, &refs))
            .collect();
        codeplug.zones = self.read_zones(app, &channel_ids);
        self.keep(&mut codeplug);
        Ok(codeplug)
    }

    // --- helpers ------------------------------------------------------------------------------

    fn line(&self, node: Node) -> u64 {
        u64::from(self.doc.text_pos_at(node.range().start).row)
    }

    fn provenance(&self, node: Node) -> Option<Provenance> {
        Some(Provenance {
            driver: DRIVER_ID.to_string(),
            file: self.file.to_string(),
            line: self.line(node),
        })
    }

    fn diag(&self, code: Code, node: Node, message: impl Into<String>) -> Diagnostic {
        Diagnostic::new(code, message)
            .file(self.file)
            .line(self.line(node))
    }

    /// A value that could not be read: reported, and the caller uses `fallback`.
    fn invalid(&mut self, rec: &Record, field: &str, what: &str, item: (ItemKind, &Id, &str)) {
        let value = rec.text(field).unwrap_or("(missing)");
        let node = rec.fields.get(field).copied().unwrap_or(rec.node);
        let d = self
            .diag(
                Code::InvalidValue,
                node,
                format!(
                    "{} \"{}\": {field} \"{value}\" is not understood; {what}",
                    item.0.noun(),
                    item.2
                ),
            )
            .column(field)
            .item(item.0, item.1.as_str(), item.2);
        self.diags.push(d);
    }

    /// Every element named `name` below `parent`, in document order.
    fn records(&self, parent: Node<'d, 'input>, name: &str) -> Vec<Node<'d, 'input>> {
        parent
            .descendants()
            .filter(|n| n.has_tag_name(name))
            .collect()
    }

    /// Reports a record whose identifier repeats one already read; returns true if it is new.
    fn first_with_id(&mut self, seen: &mut Vec<u32>, id: u32, node: Node, what: &str) -> bool {
        if seen.contains(&id) {
            let d = self.diag(
                Code::RecordSkipped,
                node,
                format!("A second {what} with ListID {id} was skipped"),
            );
            self.diags.push(d);
            return false;
        }
        seen.push(id);
        true
    }

    fn add_source(
        &mut self,
        kind: ItemKind,
        id: &Id,
        node: Node<'d, 'input>,
        cps_id: u32,
        complete: bool,
    ) {
        self.sources.push(Source {
            kind,
            id: id.clone(),
            node,
            cps_id,
            complete,
        });
    }

    // --- keeping what the model does not hold -------------------------------------------------

    /// Stores the document without the records read into the model in the codeplug's extras,
    /// and in each item's extras how its record differs from the one plungle would write.
    fn keep(&mut self, codeplug: &mut Codeplug) {
        let Ok(defaults) = Defaults::load() else {
            return;
        };
        let mut refs = Refs::default();
        for source in &self.sources {
            refs.insert(source.kind, &source.id, source.cps_id);
        }
        let mut splices = Vec::new();
        let mut not_kept = Vec::new();
        for source in &self.sources {
            splices.push(xml::remove(self.src, source.node));
            let kept = match source.kind {
                ItemKind::Channel => codeplug
                    .channels
                    .iter_mut()
                    .find(|c| c.id == source.id)
                    .and_then(|c| {
                        let kept = self.keep_channel(c, source, &defaults, &refs)?;
                        Some((&mut c.extras, kept))
                    }),
                ItemKind::Talkgroup => codeplug
                    .talkgroups
                    .iter_mut()
                    .find(|t| t.id == source.id)
                    .and_then(|t| {
                        let kept = self.keep_contact(t, source, &defaults)?;
                        Some((&mut t.extras, kept))
                    }),
                ItemKind::TalkgroupList => codeplug
                    .talkgroup_lists
                    .iter_mut()
                    .find(|l| l.id == source.id)
                    .and_then(|l| {
                        let members = refs.targets(ItemKind::Talkgroup, &l.talkgroups);
                        let kept = self.keep_list(
                            source,
                            &RX_LISTS,
                            &defaults.rx_list,
                            &l.name,
                            members,
                            None,
                        )?;
                        Some((&mut l.extras, kept))
                    }),
                ItemKind::ScanList => codeplug
                    .scan_lists
                    .iter_mut()
                    .find(|l| l.id == source.id)
                    .and_then(|l| {
                        let members = refs.targets(ItemKind::Channel, &l.channels);
                        let kept = self.keep_list(
                            source,
                            &SCAN_LISTS,
                            &defaults.scan_list,
                            &l.name,
                            members,
                            None,
                        )?;
                        Some((&mut l.extras, kept))
                    }),
                _ => codeplug
                    .zones
                    .iter_mut()
                    .enumerate()
                    .find(|(_, z)| z.id == source.id)
                    .and_then(|(i, z)| {
                        let members = refs.targets(ItemKind::Channel, &z.channels);
                        // ZP_ZI counts the Channel Pool too.
                        let pool_before = self.pool.is_some_and(|(_, at)| at <= i);
                        let index = i + 1 + usize::from(pool_before);
                        let kept = self.keep_list(
                            source,
                            &ZONES,
                            &defaults.zone,
                            &z.name,
                            members,
                            Some(index),
                        )?;
                        Some((&mut z.extras, kept))
                    }),
            };
            match kept {
                Some((extras, kept)) => {
                    extras.insert(DRIVER_ID.to_string(), kept);
                }
                None => not_kept.push(source.node),
            }
        }
        if let Some((pool, position)) = self.pool {
            for member in children(pool, ZONES.member) {
                splices.push(xml::remove(self.src, member));
            }
            put(
                &mut codeplug.extras,
                KEY_POOL_POSITION,
                position.to_string(),
            );
        }
        put(
            &mut codeplug.extras,
            KEY_DOCUMENT,
            xml::apply(self.src, splices),
        );
        for node in not_kept {
            let d = self.diag(
                Code::UnsupportedFeature,
                node,
                "This record is not laid out as the CPS writes it, so its settings that \
                     plungle does not convert were not kept; writing uses plungle's defaults \
                     for them",
            );
            self.diags.push(d);
        }
    }

    fn keep_channel(
        &self,
        channel: &Channel,
        source: &Source,
        defaults: &Defaults,
        refs: &Refs,
    ) -> Option<BTreeMap<String, String>> {
        let actual = Rec::from_node(self.src, source.node)?;
        let name = xml::escape(&channel.name);
        let out = write::channel_out(channel, source.cps_id, name, refs, &mut Diagnostics::new())?;
        let predicted = records::channel_record(defaults.channel(out.personality()), &out);
        let mut kept = BTreeMap::new();
        kept.insert(KEY_LIST_ID.to_string(), source.cps_id.to_string());
        kept.insert(KEY_TYPE.to_string(), out.personality().to_string());
        records::diff(&actual, &predicted, "", &mut kept);
        Some(kept)
    }

    fn keep_contact(
        &self,
        talkgroup: &Talkgroup,
        source: &Source,
        defaults: &Defaults,
    ) -> Option<BTreeMap<String, String>> {
        let actual = Rec::from_node(self.src, source.node)?;
        let list_id = actual.tag.attr("ListID")?.parse().ok()?;
        let out = write::contact_out(talkgroup, source.cps_id, xml::escape(&talkgroup.name));
        let predicted = records::contact_record(&defaults.contact, list_id, &out);
        let mut kept = BTreeMap::new();
        kept.insert(KEY_LIST_LET_ID.to_string(), source.cps_id.to_string());
        records::diff(&actual, &predicted, "", &mut kept);
        Some(kept)
    }

    /// `targets`: the CPS identifiers of the members read into the model.
    fn keep_list(
        &self,
        source: &Source,
        kind: &ListKind,
        default: &List,
        name: &str,
        targets: Vec<u32>,
        zone_index: Option<usize>,
    ) -> Option<BTreeMap<String, String>> {
        let actual = List::from_node(self.src, source.node)?;
        let mut kept = BTreeMap::new();
        kept.insert(KEY_LIST_ID.to_string(), source.cps_id.to_string());
        let mut let_ids = Vec::new();
        // Members are kept only when all were read: otherwise they no longer line up.
        if source.complete && targets.len() == actual.members.len() {
            for member in &actual.members {
                let_ids.push(member.tag.attr("ListLetID")?.parse::<u32>().ok()?);
            }
            let text: Vec<String> = let_ids.iter().map(u32::to_string).collect();
            kept.insert(KEY_MEMBER_IDS.to_string(), text.join(" "));
        }
        let out = ListOut {
            list_id: source.cps_id,
            name: xml::escape(name),
            members: let_ids.into_iter().zip(targets).collect(),
            zone_index,
        };
        let predicted = records::list_record(default, kind, &out, None, false);
        records::diff_list(&actual, &predicted, &mut kept);
        Some(kept)
    }

    // --- radio ID -----------------------------------------------------------------------------

    /// The radio's one DMR ID (`RC_SUBSCRIBERID`) and its name (`RC_RADIOALIAS`).
    fn read_radio_id(&mut self, app: Node<'d, 'input>) -> Vec<RadioId> {
        let Some(node) = self.records(app, RADIO_CONFIG).into_iter().next() else {
            return Vec::new();
        };
        let rec = Record::new(node);
        let name = rec.text("RC_RADIOALIAS").unwrap_or_default().to_string();
        let Some(number) = rec.text("RC_SUBSCRIBERID") else {
            return Vec::new();
        };
        match DmrNumber::parse(number) {
            Ok(number) => {
                let id = IdAllocator::new().allocate(&name, "radio-id");
                vec![RadioId {
                    id,
                    name,
                    number,
                    provenance: self.provenance(node),
                    extras: Extras::new(),
                }]
            }
            Err(e) => {
                let d = self
                    .diag(
                        Code::InvalidValue,
                        node,
                        format!("The radio ID was not read: {e}"),
                    )
                    .column("RC_SUBSCRIBERID");
                self.diags.push(d);
                Vec::new()
            }
        }
    }

    // --- contacts and RX group lists ----------------------------------------------------------

    /// Digital contacts. Returns them and a map from `ListLetID` to model id.
    fn read_contacts(&mut self, app: Node<'d, 'input>) -> (Vec<Talkgroup>, HashMap<u32, Id>) {
        let mut talkgroups = Vec::new();
        let mut ids = HashMap::new();
        let mut alloc = IdAllocator::new();
        let mut seen = Vec::new();
        for node in self.records(app, CONTACT) {
            let rec = Record::new(node);
            let Some(list_let_id) = rec.id("ListLetID") else {
                let d = self.diag(
                    Code::RecordSkipped,
                    node,
                    "A contact without ListLetID was skipped",
                );
                self.diags.push(d);
                continue;
            };
            if !self.first_with_id(&mut seen, list_let_id, node, "contact") {
                continue;
            }
            let name = rec.text("DU_CALLALIAS").unwrap_or_default().to_string();
            let call_type = match rec.text("DU_CALLTYPE") {
                Some("GRPCALL") => CallType::Group,
                Some("PRIVCALL") => CallType::Private,
                Some("DGTLALLSYSCALL") => CallType::AllCall,
                other => {
                    let d = self.diag(
                        Code::RecordSkipped,
                        node,
                        format!(
                            "Contact \"{name}\" was skipped: call type \"{}\" is not supported",
                            other.unwrap_or("(missing)")
                        ),
                    );
                    self.diags.push(d);
                    continue;
                }
            };
            let number = match DmrNumber::parse(rec.text("DU_CALLLSTID").unwrap_or_default()) {
                Ok(n) => n,
                Err(e) => {
                    let d = self.diag(
                        Code::RecordSkipped,
                        node,
                        format!("Contact \"{name}\" was skipped: {e}"),
                    );
                    self.diags.push(d);
                    continue;
                }
            };
            let id = alloc.allocate(&name, "contact");
            // Any ring style other than the default (no ring) counts as an alert.
            let alert = rec.text("DU_RINGTYPE").unwrap_or(records::NO_RING) != records::NO_RING;
            ids.insert(list_let_id, id.clone());
            self.add_source(ItemKind::Talkgroup, &id, node, list_let_id, true);
            talkgroups.push(Talkgroup {
                id,
                name,
                number,
                call_type,
                alert,
                provenance: self.provenance(node),
                extras: Extras::new(),
            });
        }
        (talkgroups, ids)
    }

    /// RX group lists. Returns them and a map from `ListID` to model id.
    fn read_rx_lists(
        &mut self,
        app: Node<'d, 'input>,
        contacts: &HashMap<u32, Id>,
    ) -> (Vec<TalkgroupList>, HashMap<u32, Id>) {
        let mut lists = Vec::new();
        let mut ids = HashMap::new();
        let mut alloc = IdAllocator::new();
        let mut seen = Vec::new();
        for node in self.records(app, RX_LISTS.list) {
            let Some(list_id) = Record::new(node).id("ListID") else {
                continue;
            };
            if !self.first_with_id(&mut seen, list_id, node, "RX group list") {
                continue;
            }
            let name = header(node, RX_LISTS.header)
                .and_then(|h| h.text(RX_LISTS.alias))
                .unwrap_or_default()
                .to_string();
            let id = alloc.allocate(&name, "rx-list");
            let mut talkgroups = Vec::new();
            let members = children(node, RX_LISTS.member);
            for &member in &members {
                let rec = Record::new(member);
                match rec.reference(RX_LISTS.member_ref) {
                    Some((CONTACT, n)) => match contacts.get(&n) {
                        Some(tg) => talkgroups.push(tg.clone()),
                        None => self.unresolved(member, "RX group list", &name, "contact", n),
                    },
                    Some((kind, _)) => {
                        self.unsupported_member(member, "RX group list", &name, kind)
                    }
                    None => {}
                }
            }
            ids.insert(list_id, id.clone());
            let complete = talkgroups.len() == members.len();
            self.add_source(ItemKind::TalkgroupList, &id, node, list_id, complete);
            lists.push(TalkgroupList {
                id,
                name,
                talkgroups,
                provenance: self.provenance(node),
                extras: Extras::new(),
            });
        }
        (lists, ids)
    }

    fn unresolved(&mut self, node: Node, owner_kind: &str, owner: &str, kind: &str, id: u32) {
        let d = self.diag(
            Code::UnresolvedReference,
            node,
            format!("{owner_kind} \"{owner}\" refers to {kind} {id}, which does not exist; the reference was dropped"),
        );
        self.diags.push(d);
    }

    fn unsupported_member(&mut self, node: Node, owner_kind: &str, owner: &str, kind: &str) {
        let d = self.diag(
            Code::UnsupportedFeature,
            node,
            format!("{owner_kind} \"{owner}\" has a member of kind {kind}, which plungle does not read; it was left out"),
        );
        self.diags.push(d);
    }

    // --- channels -------------------------------------------------------------------------------

    /// Every channel record of a type plungle reads, with its model id.
    fn collect_channels(&mut self, app: Node<'d, 'input>) -> Vec<RawChannel<'d, 'input>> {
        let mut raw = Vec::new();
        let mut alloc = IdAllocator::new();
        let mut seen = Vec::new();
        for node in self.records(app, CHANNEL) {
            let record = Record::new(node);
            let name = record
                .text("CP_CNVPERSALIAS")
                .unwrap_or_default()
                .to_string();
            let Some(list_id) = record.id("ListID") else {
                let d = self.diag(
                    Code::RecordSkipped,
                    node,
                    format!("Channel \"{name}\" has no ListID and was skipped"),
                );
                self.diags.push(d);
                continue;
            };
            if !self.first_with_id(&mut seen, list_id, node, "channel") {
                continue;
            }
            match record.text("CP_PERSTYPE") {
                Some(ANALOG | DIGITAL) => {}
                other => {
                    let d = self.diag(
                        Code::UnsupportedFeature,
                        node,
                        format!(
                            "Channel \"{name}\" was left out: its type \"{}\" (not conventional \
                             analog or DMR) is not supported",
                            other.unwrap_or("(missing)")
                        ),
                    );
                    self.diags.push(d);
                    continue;
                }
            }
            let id = alloc.allocate(&name, "channel");
            raw.push(RawChannel {
                record,
                list_id,
                id,
            });
        }
        raw
    }

    fn read_channel(&mut self, raw: &RawChannel<'d, 'input>, refs: &IdMaps) -> Option<Channel> {
        let rec = &raw.record;
        let name = rec.text("CP_CNVPERSALIAS").unwrap_or_default().to_string();
        let item = (ItemKind::Channel, &raw.id, name.as_str());

        let Some(rx_frequency) = rec
            .text("CP_RXFREQ")
            .and_then(|t| Frequency::parse_mhz(t).ok())
        else {
            let d = self
                .diag(
                    Code::RecordSkipped,
                    rec.node,
                    format!(
                        "Channel \"{name}\" was skipped: its receive frequency could not be read"
                    ),
                )
                .column("CP_RXFREQ");
            self.diags.push(d);
            return None;
        };
        let mut rx_only = rec.text("CP_RXONLYEN") == Some("1");
        let tx_frequency = match rec.text("CP_TXFREQ").map(Frequency::parse_mhz) {
            Some(Ok(f)) => f,
            _ => {
                // Never guess a transmit frequency: the channel becomes receive only.
                self.invalid(rec, "CP_TXFREQ", "the channel was made receive only", item);
                rx_only = true;
                rx_frequency
            }
        };

        let power = match rec.text("CP_TXPWR") {
            Some("HIGHPWR") => high_power(tx_frequency),
            Some("LOWPWR") => LOW_POWER,
            _ => {
                self.invalid(rec, "CP_TXPWR", "low power (1 W) was used", item);
                LOW_POWER
            }
        };
        let tx_timeout = match rec.text("CP_TOT").map(str::parse::<u32>) {
            Some(Ok(0)) => Timeout::Off,
            Some(Ok(seconds)) => Timeout::Seconds(seconds),
            _ => {
                self.invalid(rec, "CP_TOT", "the radio's default was used", item);
                Timeout::Default
            }
        };
        let is_dmr = rec.text("CP_PERSTYPE") == Some(DIGITAL);
        let tx_permit = match (rec.text("CP_TXINHXPLEN"), is_dmr) {
            (Some("ALWAYS"), _) => TxPermit::Always,
            (Some("ONCHNNLFREE"), _) => TxPermit::ChannelFree,
            // "Color Code Free": blocked only by traffic with the channel's own color code.
            (Some("MTCHCLRCD"), true) => TxPermit::DifferentColorCode,
            _ => {
                // Unknown (the analog "Correct PL" spelling has not been seen yet): the more
                // careful reading.
                self.invalid(rec, "CP_TXINHXPLEN", "\"Channel Free\" was used", item);
                TxPermit::ChannelFree
            }
        };
        let scan_list = match rec.reference(records::scan_list_field(is_dmr)) {
            Some((kind, n)) if kind == SCAN_LISTS.header => match refs.scan_lists.get(&n) {
                Some(id) => Some(id.clone()),
                None => {
                    self.unresolved(rec.node, "Channel", &name, "scan list", n);
                    None
                }
            },
            Some((kind, _)) => {
                self.unsupported_member(rec.node, "Channel", &name, kind);
                None
            }
            None => None,
        };

        let mode = if is_dmr {
            Mode::Dmr(self.read_dmr(rec, refs, item))
        } else {
            Mode::Fm(self.read_fm(rec, item))
        };
        self.add_source(ItemKind::Channel, &raw.id, rec.node, raw.list_id, true);
        Some(Channel {
            id: raw.id.clone(),
            name,
            rx_frequency,
            tx_frequency,
            rx_only,
            power,
            tx_timeout,
            tx_permit,
            scan: ChannelScan {
                skip_zone: false,
                skip_all: false,
                scan_list,
            },
            mode,
            provenance: self.provenance(rec.node),
            extras: Extras::new(),
        })
    }

    fn read_fm(&mut self, rec: &Record, item: (ItemKind, &Id, &str)) -> FmSettings {
        let bandwidth = match rec.text("CP_CHNLBWDTH") {
            Some("STR_12PT5KHZ") => FmSettings::NARROW,
            Some("STR_20KHZ") => Frequency::from_hz(20_000),
            Some("STR_25KHZ") => FmSettings::WIDE,
            _ => {
                self.invalid(rec, "CP_CHNLBWDTH", "12.5 kHz was used", item);
                FmSettings::NARROW
            }
        };
        // `CP_SQCHSET` is Normal (the radio's usual level) or Tight, which has no percentage:
        // it stays in the channel's kept settings.
        let rx_tone = self.read_tone(
            rec,
            ["CP_XSQCHTY", "CP_RXTPLFREQ", "CP_RXDPLCD", "CP_RXDPLINV"],
            item,
        );
        let tx_tone = self.read_tone(
            rec,
            ["CP_TXSQCHTY", "CP_TXTTPLFREQ", "CP_TXTDPLCD", "CP_TXDPLINV"],
            item,
        );
        FmSettings {
            bandwidth,
            squelch: Squelch::Default,
            rx_tone,
            tx_tone,
        }
    }

    /// A tone from its squelch type (`CSQ` carrier, `TPL` CTCSS, `DPL` DCS), CTCSS frequency, DCS
    /// code (octal digits) and DCS inversion flag. A value that can't be read is left out with a
    /// warning (for RX that opens squelch to every signal, for TX no tone is sent).
    fn read_tone(
        &mut self,
        rec: &Record,
        [kind, freq, code, invert]: [&str; 4],
        item: (ItemKind, &Id, &str),
    ) -> Option<Tone> {
        let result = match rec.text(kind) {
            Some("CSQ") | None => return None,
            Some("TPL") => CtcssTone::parse_hz(rec.text(freq).unwrap_or_default())
                .map(Tone::Ctcss)
                .map_err(|_| freq),
            Some("DPL") => {
                let polarity = if rec.text(invert) == Some("1") {
                    DcsPolarity::Inverted
                } else {
                    DcsPolarity::Normal
                };
                DcsCode::new(rec.text(code).unwrap_or_default(), polarity)
                    .map(Tone::Dcs)
                    .map_err(|_| code)
            }
            Some(_) => Err(kind),
        };
        match result {
            Ok(tone) => Some(tone),
            Err(field) => {
                self.invalid(rec, field, "the tone was left out", item);
                None
            }
        }
    }

    fn read_dmr(
        &mut self,
        rec: &Record,
        refs: &IdMaps,
        item: (ItemKind, &Id, &str),
    ) -> DmrSettings {
        let timeslot = match rec.text("CP_SLTASSGMNT") {
            Some("SLOT1") => Timeslot::One,
            Some("SLOT2") => Timeslot::Two,
            _ => {
                self.invalid(rec, "CP_SLTASSGMNT", "timeslot 1 was used", item);
                Timeslot::One
            }
        };
        let color_code = match rec
            .text("CP_COLORCODE")
            .and_then(|t| t.parse::<u8>().ok())
            .and_then(|v| ColorCode::new(v).ok())
        {
            Some(cc) => cc,
            None => {
                self.invalid(rec, "CP_COLORCODE", "color code 1 was used", item);
                ColorCode::new(1).unwrap_or_default()
            }
        };
        let talkgroup = match rec.reference("CP_UKPPERS") {
            Some((CONTACT, n)) => refs.contacts.get(&n).cloned().or_else(|| {
                self.unresolved(rec.node, "Channel", item.2, "contact", n);
                None
            }),
            Some((kind, _)) => {
                self.unsupported_member(rec.node, "Channel", item.2, kind);
                None
            }
            None => None,
        };
        let talkgroup_list = match rec.reference("CP_TGLISTIT") {
            Some((kind, n)) if kind == RX_LISTS.header => {
                refs.rx_lists.get(&n).cloned().or_else(|| {
                    self.unresolved(rec.node, "Channel", item.2, "RX group list", n);
                    None
                })
            }
            Some((kind, _)) => {
                self.unsupported_member(rec.node, "Channel", item.2, kind);
                None
            }
            None => None,
        };
        DmrSettings {
            timeslot,
            color_code,
            talkgroup,
            talkgroup_list,
            radio_id: None,
        }
    }

    // --- scan lists and zones -----------------------------------------------------------------

    fn read_scan_lists(
        &mut self,
        app: Node<'d, 'input>,
        channels: &HashMap<u32, Id>,
    ) -> (Vec<ScanList>, HashMap<u32, Id>) {
        let mut lists = Vec::new();
        let mut ids = HashMap::new();
        let mut alloc = IdAllocator::new();
        let mut seen = Vec::new();
        for node in self.records(app, SCAN_LISTS.list) {
            let Some(list_id) = Record::new(node).id("ListID") else {
                continue;
            };
            if !self.first_with_id(&mut seen, list_id, node, "scan list") {
                continue;
            }
            let name = header(node, SCAN_LISTS.header)
                .and_then(|h| h.text(SCAN_LISTS.alias))
                .unwrap_or_default()
                .to_string();
            let id = alloc.allocate(&name, "scan-list");
            let (members, complete) = self.members(node, &SCAN_LISTS, channels, "Scan list", &name);
            ids.insert(list_id, id.clone());
            self.add_source(ItemKind::ScanList, &id, node, list_id, complete);
            lists.push(ScanList {
                id,
                name,
                channels: members,
                provenance: self.provenance(node),
                extras: Extras::new(),
            });
        }
        (lists, ids)
    }

    /// Zones, except the "Channel Pool" (zone type 0), which holds the channels in no zone.
    fn read_zones(&mut self, app: Node<'d, 'input>, channels: &HashMap<u32, Id>) -> Vec<Zone> {
        let mut zones = Vec::new();
        let mut alloc = IdAllocator::new();
        for node in self.records(app, ZONES.list) {
            let head = header(node, ZONES.header);
            let name = head
                .as_ref()
                .and_then(|h| h.text(ZONES.alias))
                .unwrap_or_default()
                .to_string();
            if head.as_ref().and_then(|h| h.text("ZP_ZONETYPE")) == Some("0") {
                if self.pool.is_none() {
                    self.pool = Some((node, zones.len()));
                }
                continue;
            }
            let Some(list_id) = Record::new(node).id("ListID") else {
                continue;
            };
            let (members, complete) = self.members(node, &ZONES, channels, "Zone", &name);
            let id = alloc.allocate(&name, "zone");
            self.add_source(ItemKind::Zone, &id, node, list_id, complete);
            zones.push(Zone {
                id,
                name,
                channels: members,
                provenance: self.provenance(node),
                extras: Extras::new(),
            });
        }
        zones
    }

    /// The channels a scan list or zone refers to, in document order, and whether every member
    /// was read.
    fn members(
        &mut self,
        list: Node<'d, 'input>,
        kind: &ListKind,
        channels: &HashMap<u32, Id>,
        owner_kind: &str,
        owner: &str,
    ) -> (Vec<Id>, bool) {
        let mut members = Vec::new();
        let nodes = children(list, kind.member);
        for &member in &nodes {
            match Record::new(member).reference(kind.member_ref) {
                Some((CHANNEL, n)) => match channels.get(&n) {
                    Some(id) => members.push(id.clone()),
                    // A channel of a type plungle skips was already reported.
                    None if self.channel_exists(n) => {}
                    None => self.unresolved(member, owner_kind, owner, "channel", n),
                },
                Some((kind, _)) => self.unsupported_member(member, owner_kind, owner, kind),
                None => {}
            }
        }
        let complete = members.len() == nodes.len();
        (members, complete)
    }

    /// Whether any channel record (of any type) has this `ListID`.
    fn channel_exists(&self, list_id: u32) -> bool {
        self.doc
            .descendants()
            .filter(|n| n.has_tag_name(CHANNEL))
            .any(|n| Record::new(n).id("ListID") == Some(list_id))
    }
}

/// Maps from CPS identifiers to model ids, used when reading channels.
struct IdMaps<'m> {
    contacts: &'m HashMap<u32, Id>,
    rx_lists: &'m HashMap<u32, Id>,
    scan_lists: &'m HashMap<u32, Id>,
}

/// The direct children of `node` named `name`.
fn children<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Vec<Node<'a, 'input>> {
    node.children().filter(|n| n.has_tag_name(name)).collect()
}

/// The header record (`*_DLH_TYPE`) of a list.
fn header<'a, 'input>(list: Node<'a, 'input>, name: &str) -> Option<Record<'a, 'input>> {
    list.children()
        .find(|n| n.has_tag_name(name))
        .map(Record::new)
}

fn put(extras: &mut Extras, key: &str, value: String) {
    extras
        .entry(DRIVER_ID.to_string())
        .or_default()
        .insert(key.to_string(), value);
}
