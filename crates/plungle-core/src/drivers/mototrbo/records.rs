//! The records plungle writes (channels, contacts, list headers and members), and what each
//! item keeps of its original record.
//!
//! A new record starts from a default record of plungle's sample codeplug (the fixture, built
//! in). The values the model holds are then written into it ([`channel_record`],
//! [`contact_record`], [`list_record`]), together with the `Applicable` state the CPS gives the
//! fields that depend on them (which ones are greyed out).
//!
//! When reading, each item keeps how its record differs from the record plungle would write
//! for it, as `extras` entries ([`diff`]): the key is a field name and the value the whole field
//! as the CPS wrote it, with `ListID`/`ListLetID` as `*` (an empty value: the record lacks the
//! field). `tag` keeps a different start tag and `order` a different field order. Writing puts
//! these back ([`restore`]) before writing the model's values, so a codeplug read and written
//! again comes out as it was.

use std::collections::BTreeMap;

use roxmltree::Node;

use super::xml::{Element, List, Rec};
use super::{ANALOG, CHANNEL, CONTACT, DIGITAL, parse_xml, replace_noncharacters};
use crate::diagnostics::{Code, Diagnostic, Fatal};
use crate::model::CallType;
use crate::values::Frequency;

/// plungle's sample codeplug: the default records, and the radio settings of a codeplug written
/// from another radio's data.
pub const TEMPLATE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/motorola_xpr7550/basic.ctb.xml"
));

/// Fields an RX-only channel has greyed out (fixture: the "RX Only" channel).
const TX_FIELDS: [&str; 12] = [
    "CP_TOT",
    "CP_TOTWRN",
    "CP_TXFREQ",
    "CP_TXINHXPLEN",
    "CP_TXPWR",
    "CP_TXREFFREQ",
    "CP_TXSIGSYSIT",
    "CP_TXSIGSYSITTYPE",
    "CP_TXSIGSYSITID",
    "CP_TXSQCHTY",
    "CP_VOXSTATE",
    "CP_TOTREKEYDELAY",
];

/// Motorola's two-character PL codes of the CTCSS tones (tenths of Hz), as offered by the CPS.
/// XZ (67.0) and 0Z (254.1) are in the fixture; the rest is Motorola's published table.
const PL_CODES: [(u16, &str); 42] = [
    (670, "XZ"),
    (693, "WZ"),
    (719, "XA"),
    (744, "WA"),
    (770, "XB"),
    (797, "WB"),
    (825, "YZ"),
    (854, "YA"),
    (885, "YB"),
    (915, "ZZ"),
    (948, "ZA"),
    (974, "ZB"),
    (1000, "1Z"),
    (1035, "1A"),
    (1072, "1B"),
    (1109, "2Z"),
    (1148, "2A"),
    (1188, "2B"),
    (1230, "3Z"),
    (1273, "3A"),
    (1318, "3B"),
    (1365, "4Z"),
    (1413, "4A"),
    (1462, "4B"),
    (1514, "5Z"),
    (1567, "5A"),
    (1622, "5B"),
    (1679, "6Z"),
    (1738, "6A"),
    (1799, "6B"),
    (1862, "7Z"),
    (1928, "7A"),
    (2035, "M1"),
    (2065, "8Z"),
    (2107, "M2"),
    (2181, "M3"),
    (2257, "M4"),
    (2291, "9Z"),
    (2336, "M5"),
    (2418, "M6"),
    (2503, "M7"),
    (2541, "0Z"),
];

/// The CPS's PL code for a CTCSS tone, if it offers the tone.
pub fn pl_code(decihertz: u16) -> Option<&'static str> {
    PL_CODES
        .iter()
        .find(|(dhz, _)| *dhz == decihertz)
        .map(|(_, code)| *code)
}

// =============================================================================================
// Lists
// =============================================================================================

/// One kind of list: element names, and what its members refer to.
pub struct ListKind {
    /// The group that holds the lists.
    pub group: &'static str,
    pub list: &'static str,
    pub header: &'static str,
    pub member: &'static str,
    /// The header field with the list's name.
    pub alias: &'static str,
    /// The member's reference to what it lists, and the kind of record referred to.
    pub member_ref: &'static str,
    pub target: &'static str,
}

pub const RX_LISTS: ListKind = ListKind {
    group: "RX_TG_LIST_DLH_TYPE_GRP",
    list: "RX_TG_LIST_DLT_TYPE",
    header: "RX_TG_LIST_DLH_TYPE",
    member: "RX_TG_LIST_DLL_TYPE",
    alias: "RXTG_RXTGLISTALIAS",
    member_ref: "RXTG_DGUCLCOMP",
    target: CONTACT,
};

pub const SCAN_LISTS: ListKind = ListKind {
    group: "SCAN_PER_DLH_TYPE_GRP",
    list: "SCAN_PER_DLT_TYPE",
    header: "SCAN_PER_DLH_TYPE",
    member: "SCAN_PER_DLL_TYPE",
    alias: "SP_SCANLISTALIAS",
    member_ref: "SP_CNVPERCOMP",
    target: CHANNEL,
};

pub const ZONES: ListKind = ListKind {
    group: "ZN_PER_ASGN_DLH_TYPE_GRP",
    list: "ZN_PER_ASGN_DLT_TYPE",
    header: "ZN_PER_ASGN_DLH_TYPE",
    member: "ZN_PER_ASGN_DLL_TYPE",
    alias: "ZP_ZONEALIAS",
    member_ref: "ZP_PERSIT",
    target: CHANNEL,
};

/// The values of a list that plungle writes.
pub struct ListOut {
    pub list_id: u32,
    /// Already escaped.
    pub name: String,
    /// (`ListLetID`, identifier of the record the member refers to).
    pub members: Vec<(u32, u32)>,
    /// For zones: `ZP_ZI`, the zone's position (from 1, the Channel Pool included).
    pub zone_index: Option<usize>,
}

/// A list built from a default list (header and one member) and its kept differences.
/// Member differences are only used when `restore_members` (the list has the members it was
/// read with).
pub fn list_record(
    default: &List,
    kind: &ListKind,
    out: &ListOut,
    kept: Option<&BTreeMap<String, String>>,
    restore_members: bool,
) -> List {
    let id = out.list_id.to_string();
    let mut tag = default.tag.clone();
    let mut header = default.header.clone();
    if let Some(kept) = kept {
        if let Some(kept_tag) = kept.get(LIST_TAG).and_then(|t| Element::parse_start(t))
            && kept_tag.name == tag.name
        {
            tag = kept_tag;
        }
        restore(&mut header, kept, "");
    }
    tag.set_attr("ListID", &id);
    let mut header = header.with_ids(&id, &id);
    header.set_text(kind.alias, out.name.as_str());
    if let Some(index) = out.zone_index {
        header.set_text("ZP_ZONETYPE", "1");
        header.set_text("ZP_ZI", index.to_string());
    }
    let Some(member_default) = default.members.first() else {
        return List {
            tag,
            header,
            members: Vec::new(),
        };
    };
    let mut members = Vec::new();
    for (i, (let_id, target)) in out.members.iter().enumerate() {
        let mut member = member_default.clone();
        if let Some(kept) = kept.filter(|_| restore_members) {
            restore(&mut member, kept, &format!("#{i} "));
        }
        let mut member = member.with_ids(&id, &let_id.to_string());
        member.set_ref(kind.member_ref, Some((kind.target, *target)), 0);
        members.push(member);
    }
    let let_ids: Vec<u32> = out.members.iter().map(|(let_id, _)| *let_id).collect();
    clear_dangling_links(&mut header, kind.member, &let_ids);
    for member in &mut members {
        clear_dangling_links(member, kind.member, &let_ids);
    }
    List {
        tag,
        header,
        members,
    }
}

/// Headers and members carry links to members (`*_FTLLISHTYPE`/`*_FTLLISHID` in headers,
/// `*_NTLLISHTYPE`/`*_NTLLISHID` in members; their meaning is unknown). A link to a member
/// that is not written becomes `NULL`/0, which the CPS writes in most lists.
pub fn clear_dangling_links(rec: &mut Rec, member: &str, let_ids: &[u32]) {
    let links: Vec<String> = rec
        .fields
        .iter()
        .filter(|f| f.name.ends_with("LLISHTYPE") && f.text.as_deref() == Some(member))
        .map(|f| f.name.clone())
        .collect();
    for type_field in links {
        let Some(base) = type_field.strip_suffix("TYPE") else {
            continue;
        };
        let id_field = format!("{base}ID");
        let target = rec.text(&id_field).and_then(|t| t.parse::<u32>().ok());
        if !target.is_some_and(|t| let_ids.contains(&t)) {
            rec.set_text(&type_field, "NULL");
            rec.set_text(&id_field, "0");
        }
    }
}

/// The key of a list's kept start tag (`<ZN_PER_ASGN_DLT_TYPE ... SortType="Position">`).
pub const LIST_TAG: &str = "list tag";

/// Keeps how a read list differs from the list plungle would write.
pub fn diff_list(actual: &List, predicted: &List, kept: &mut BTreeMap<String, String>) {
    let mut actual_tag = actual.tag.clone();
    let mut predicted_tag = predicted.tag.clone();
    actual_tag.set_attr("ListID", "*");
    predicted_tag.set_attr("ListID", "*");
    if actual_tag != predicted_tag {
        kept.insert(LIST_TAG.to_string(), actual_tag.start_tag());
    }
    diff(&actual.header, &predicted.header, "", kept);
    for (i, (a, p)) in actual.members.iter().zip(&predicted.members).enumerate() {
        diff(a, p, &format!("#{i} "), kept);
    }
}

// =============================================================================================
// Channels and contacts
// =============================================================================================

/// A tone as the CPS writes it.
#[derive(Debug, Clone, PartialEq)]
pub enum ToneOut {
    Off,
    /// Frequency ("67.0") and PL code ("XZ").
    Ctcss(String, &'static str),
    /// Octal code without leading zeros ("23"), and whether it is inverted.
    Dcs(String, bool),
}

pub struct FmOut {
    pub bandwidth: &'static str,
    pub deviation: &'static str,
    pub rx_tone: ToneOut,
    pub tx_tone: ToneOut,
}

pub struct DmrOut {
    pub slot: &'static str,
    pub color_code: u8,
    /// `ListLetID` of the transmit contact.
    pub contact: Option<u32>,
    /// `ListID` of the RX group list.
    pub rx_list: Option<u32>,
}

pub enum ModeOut {
    Fm(FmOut),
    Dmr(DmrOut),
}

/// The values of a channel that plungle writes, as the CPS spells them.
pub struct ChannelOut {
    pub list_id: u32,
    /// Already escaped.
    pub name: String,
    pub rx: Frequency,
    pub tx: Frequency,
    pub rx_only: bool,
    /// `HIGHPWR`/`LOWPWR`.
    pub power: &'static str,
    /// Seconds, 0 for none; `None` keeps the record's.
    pub timeout: Option<u32>,
    pub permit: &'static str,
    /// `ListID` of the scan list.
    pub scan_list: Option<u32>,
    pub mode: ModeOut,
}

impl ChannelOut {
    pub fn personality(&self) -> &'static str {
        match self.mode {
            ModeOut::Fm(_) => ANALOG,
            ModeOut::Dmr(_) => DIGITAL,
        }
    }
}

/// A channel record: `base` (a default or restored record of the same type) with the values
/// of `c` written into it.
pub fn channel_record(base: &Rec, c: &ChannelOut) -> Rec {
    let id = c.list_id.to_string();
    let mut rec = base.with_ids(&id, &id);
    rec.set_text("CP_CNVPERSALIAS", c.name.as_str());
    rec.set_text("CP_PERSTYPE", c.personality());
    rec.set_text("CP_RXFREQ", c.rx.format_mhz(6));
    rec.set_text("CP_TXFREQ", c.tx.format_mhz(6));
    rec.set_text("CP_RXONLYEN", if c.rx_only { "1" } else { "0" });
    rec.set_text("CP_TXPWR", c.power);
    if let Some(seconds) = c.timeout {
        rec.set_text("CP_TOT", seconds.to_string());
    }
    rec.set_text("CP_TXINHXPLEN", c.permit);
    let scan = c.scan_list.map(|id| (SCAN_LISTS.header, id));
    let is_dmr = matches!(c.mode, ModeOut::Dmr(_));
    rec.set_ref(scan_list_field(is_dmr), scan, 0);

    // What the CPS greys out (fixture, CPS 16): the transmit settings of an RX-only channel,
    // the re-key delay without a timeout, the "channel free" RSSI threshold unless TX is only
    // allowed on a free channel.
    let tx = !c.rx_only;
    for field in TX_FIELDS {
        rec.set_enabled(field, tx);
    }
    let timeout = rec.text("CP_TOT").and_then(|t| t.parse::<u32>().ok());
    rec.set_enabled("CP_TOTREKEYDELAY", tx && timeout != Some(0));
    rec.set_enabled(
        "CP_MTSTFCCTP1RSSITHRSHD_SUBS",
        tx && c.permit == "ONCHNNLFREE",
    );

    match &c.mode {
        ModeOut::Fm(fm) => {
            rec.set_text("CP_CHNLBWDTH", fm.bandwidth);
            rec.set_text("CP_TXDEV", fm.deviation);
            let rx_fields = [
                "CP_XSQCHTY",
                "CP_RXTPLFREQ",
                "CP_RXTPLCODE",
                "CP_RXDPLCD",
                "CP_RXDPLINV",
            ];
            let tx_fields = [
                "CP_TXSQCHTY",
                "CP_TXTTPLFREQ",
                "CP_TXTPLCODE",
                "CP_TXTDPLCD",
                "CP_TXDPLINV",
            ];
            set_tone(&mut rec, rx_fields, &fm.rx_tone, true);
            set_tone(&mut rec, tx_fields, &fm.tx_tone, tx);
            // Unmute rule with an RX tone; reverse burst with a TX PL tone, turn-off code with a
            // TX DPL code. Talkaround and ARTS on repeater channels (inferred: the fixture's
            // two repeater channels are also its only ones with tones).
            let tx_tone = if tx { &fm.tx_tone } else { &ToneOut::Off };
            rec.set_enabled("CP_UNMUTETYPE", fm.rx_tone != ToneOut::Off);
            rec.set_enabled("CP_REVBURST", matches!(tx_tone, ToneOut::Ctcss(..)));
            rec.set_enabled("CP_TOCEN", matches!(tx_tone, ToneOut::Dcs(..)));
            rec.set_enabled("CP_TALKAROUNDEN", c.rx != c.tx);
            rec.set_enabled("CP_ARTSMODETYPE", c.rx != c.tx);
        }
        ModeOut::Dmr(dmr) => {
            rec.set_text("CP_SLTASSGMNT", dmr.slot);
            rec.set_text("CP_COLORCODE", dmr.color_code.to_string());
            let contact = dmr.contact.map(|id| (CONTACT, id));
            rec.set_ref("CP_UKPPERS", contact, 0);
            let list = dmr.rx_list.map(|id| (RX_LISTS.header, id));
            rec.set_ref("CP_TGLISTIT", list, 0);
        }
    }
    rec
}

/// The channel's scan list: `CP_SCANPERSLISTIT` on analog channels, `CP_SCNROAMLISTIT` ("Scan/
/// Roam List") on digital ones; the other is `NA` (fixture, inferred: no channel there has one).
pub fn scan_list_field(is_dmr: bool) -> &'static str {
    if is_dmr {
        "CP_SCNROAMLISTIT"
    } else {
        "CP_SCANPERSLISTIT"
    }
}

/// Writes one direction's tone: squelch type, then the PL or DPL fields, which the CPS greys
/// out unless that kind of tone is used (and the direction is `enabled`).
fn set_tone(
    rec: &mut Rec,
    [kind, freq, code, dpl, invert]: [&str; 5],
    tone: &ToneOut,
    enabled: bool,
) {
    let (name, pl, dcs) = match tone {
        ToneOut::Off => ("CSQ", false, false),
        ToneOut::Ctcss(hz, pl_code) => {
            rec.set_text(freq, hz.as_str());
            rec.set_text(code, format!("STR_{pl_code}"));
            ("TPL", true, false)
        }
        ToneOut::Dcs(octal, inverted) => {
            rec.set_text(dpl, octal.as_str());
            rec.set_text(invert, if *inverted { "1" } else { "0" });
            ("DPL", false, true)
        }
    };
    rec.set_text(kind, name);
    rec.set_enabled(freq, enabled && pl);
    rec.set_enabled(code, enabled && pl);
    rec.set_enabled(dpl, enabled && dcs);
    rec.set_enabled(invert, enabled && dcs);
}

/// The values of a contact that plungle writes.
pub struct ContactOut {
    pub let_id: u32,
    /// Already escaped.
    pub name: String,
    pub number: u32,
    pub call_type: CallType,
    pub alert: bool,
}

/// A contact record (a member of the contact list `list_id`).
pub fn contact_record(base: &Rec, list_id: u32, c: &ContactOut) -> Rec {
    let mut rec = base.with_ids(&list_id.to_string(), &c.let_id.to_string());
    let (call_type, part) = match c.call_type {
        CallType::Group => ("GRPCALL", "1"),
        CallType::Private => ("PRIVCALL", "2"),
        CallType::AllCall => ("DGTLALLSYSCALL", "3"),
    };
    rec.set_text("DU_CALLALIAS", c.name.as_str());
    rec.set_text("DU_CALLLSTID", c.number.to_string());
    rec.set_text("DU_CALLTYPE", call_type);
    rec.set_text("DU_CALLTYPEPART1", part);
    // An all call has no ID, routing, text message alert or ring style (fixture: "ALL CALL").
    let all = c.call_type == CallType::AllCall;
    let state =
        |not_all: &'static str, all_state: &'static str| if all { all_state } else { not_all };
    rec.set_attr("DU_CALLLSTID", "Applicable", state("Enabled", "Disabled"));
    rec.set_attr("DU_ROUTETYPE", "Applicable", state("Enabled", "NA"));
    rec.set_attr(
        "DU_TXTMSGALTTNTP",
        "Applicable",
        state("Enabled", "Disabled"),
    );
    rec.set_attr("DU_RINGTYPE", "Applicable", state("Enabled", "Disabled"));
    // The ring style for an alert is not known; one that is kept is left alone.
    if !c.alert {
        rec.set_text("DU_RINGTYPE", NO_RING);
    }
    rec
}

/// `DU_RINGTYPE` of a contact without a call alert.
pub const NO_RING: &str = "NOSTYLE";

// =============================================================================================
// Default records
// =============================================================================================

/// The records new items start from, taken from [`TEMPLATE`].
pub struct Defaults {
    pub analog: Rec,
    pub digital: Rec,
    pub contact: Rec,
    pub rx_list: List,
    pub scan_list: List,
    pub zone: List,
}

impl Defaults {
    pub fn load() -> Result<Defaults, Fatal> {
        let xml = replace_noncharacters(TEMPLATE);
        let doc = parse_xml(&xml).map_err(|_| internal("cannot be parsed"))?;
        let find = |tag: &str, field: &str, value: &str| {
            doc.descendants()
                .filter(|n| n.has_tag_name(tag))
                .find(|n| child_text(*n, field) == Some(value))
        };
        let record = |tag: &str, field: &str, value: &str| {
            find(tag, field, value)
                .and_then(|n| Rec::from_node(TEMPLATE, n))
                .ok_or_else(|| internal(value))
        };
        // A list with only its first member; chosen lists have no links between members.
        let list = |kind: &ListKind, name: &str| {
            find(kind.header, kind.alias, name)
                .and_then(|header| header.parent())
                .and_then(|n| List::from_node(TEMPLATE, n))
                .map(|mut list| {
                    list.members.truncate(1);
                    list
                })
                .ok_or_else(|| internal(name))
        };
        Ok(Defaults {
            analog: record(CHANNEL, "CP_CNVPERSALIAS", "Power Low")?,
            digital: record(CHANNEL, "CP_CNVPERSALIAS", "DMR S2 CC15")?,
            contact: record(CONTACT, "DU_CALLALIAS", "LOCAL 9")?,
            rx_list: list(&RX_LISTS, "Brandmeister")?,
            scan_list: list(&SCAN_LISTS, "Digital Scan")?,
            zone: list(&ZONES, "Digital Zone")?,
        })
    }

    pub fn channel(&self, personality: &str) -> &Rec {
        if personality == ANALOG {
            &self.analog
        } else {
            &self.digital
        }
    }
}

fn child_text<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.children().find(|n| n.has_tag_name(name))?.text()
}

/// The built-in sample is checked by the tests, so this is not expected to happen.
fn internal(what: &str) -> Fatal {
    Diagnostic::new(
        Code::WrongFormat,
        format!("plungle's built-in MOTOTRBO sample codeplug is damaged ({what})"),
    )
    .help("This is a bug in plungle; please report it.")
    .into()
}

// =============================================================================================
// Kept differences
// =============================================================================================

/// Whether an extras key names a field (`CP_TXDEV`), not one of plungle's own keys (`ListID`,
/// `order`, `#2 ZP_LLEQ`).
fn is_field_name(key: &str) -> bool {
    key.starts_with(|c: char| c.is_ascii_uppercase())
        && key
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// Keeps (as `prefix` + key) how `actual` differs from `predicted`, the record plungle writes
/// for the same item.
pub fn diff(actual: &Rec, predicted: &Rec, prefix: &str, kept: &mut BTreeMap<String, String>) {
    let actual = actual.with_ids("*", "*");
    let predicted = predicted.with_ids("*", "*");
    let mut found = BTreeMap::new();
    if actual.tag != predicted.tag {
        found.insert("tag".to_string(), actual.tag.start_tag());
    }
    for field in &actual.fields {
        if predicted.field(&field.name) != Some(field) {
            found.insert(field.name.clone(), field.to_xml());
        }
    }
    for field in &predicted.fields {
        if actual.field(&field.name).is_none() {
            found.insert(field.name.clone(), String::new());
        }
    }
    // The order is kept only when restoring the other differences does not give it.
    let mut restored = predicted.clone();
    restore(&mut restored, &found, "");
    if names(&restored) != names(&actual) {
        found.insert("order".to_string(), names(&actual).join(" "));
    }
    for (key, value) in found {
        kept.insert(format!("{prefix}{key}"), value);
    }
}

fn names(rec: &Rec) -> Vec<&str> {
    rec.fields.iter().map(|f| f.name.as_str()).collect()
}

/// Puts kept differences (the keys starting with `prefix`) back into a record. Returns the keys
/// whose values cannot be used (edited by hand).
pub fn restore(rec: &mut Rec, kept: &BTreeMap<String, String>, prefix: &str) -> Vec<String> {
    let mut unusable = Vec::new();
    let mut order = None;
    for (key, value) in kept {
        let Some(name) = key.strip_prefix(prefix) else {
            continue;
        };
        if name == "order" {
            order = Some(value);
        } else if name == "tag" {
            match Element::parse_start(value) {
                Some(tag) if tag.name == rec.tag.name && tag.text.is_none() => rec.tag = tag,
                _ => unusable.push(key.clone()),
            }
        } else if is_field_name(name) {
            if value.is_empty() {
                rec.fields.retain(|f| f.name != name);
                continue;
            }
            match Element::parse(value) {
                Some(field) if field.name == name => {
                    match rec.fields.iter_mut().find(|f| f.name == name) {
                        Some(slot) => *slot = field,
                        None => rec.fields.push(field),
                    }
                }
                _ => unusable.push(key.clone()),
            }
        }
    }
    if let Some(order) = order {
        let mut rest = std::mem::take(&mut rec.fields);
        for name in order.split(' ') {
            if let Some(i) = rest.iter().position(|f| f.name == name) {
                rec.fields.push(rest.remove(i));
            }
        }
        rec.fields.append(&mut rest);
    }
    unusable
}
