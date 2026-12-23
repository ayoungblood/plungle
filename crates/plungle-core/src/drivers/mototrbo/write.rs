//! Writing the model into a MOTOTRBO CPS 16 codeplug document.
//!
//! The document is the one kept when the codeplug was read (`extras`), or plungle's sample
//! codeplug when there is none. Writing replaces the records plungle models (channels,
//! contacts, RX group lists, scan lists, zones and the Channel Pool's members) and the radio ID,
//! and leaves the rest of the document as it is. Everything changed or left out is reported.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use roxmltree::{Document, Node, NodeId};

use super::read::{
    self, KEY_DOCUMENT, KEY_LIST_ID, KEY_LIST_LET_ID, KEY_MEMBER_IDS, KEY_POOL_POSITION, KEY_TYPE,
};
use super::records::{
    self, ChannelOut, ContactOut, Defaults, DmrOut, FmOut, ListKind, ListOut, ModeOut, NO_RING,
    RX_LISTS, SCAN_LISTS, TEMPLATE, ToneOut, ZONES,
};
use super::xml::{self, Element, List, Rec, Splice};
use super::{
    APP_PARTITION, CHANNEL, CHANNEL_GROUP, CONTACT, CONTACT_LIST, DRIVER_ID, INFO, LOW_POWER,
    OUTPUT_FILE, RADIO_CONFIG, VERIFIED_VERSIONS, high_power, parse_xml, replace_noncharacters,
};
use crate::diagnostics::{Code, Diagnostic, Diagnostics, Fatal, ItemKind};
use crate::model::{CallType, Channel, Codeplug, FmSettings, Id, Mode, Talkgroup, TxPermit};
use crate::package::FileSet;
use crate::values::{DcsPolarity, Frequency, Power, Squelch, Timeout, Timeslot, Tone};

/// Transmit timeouts: 15 to 495 s in steps of 15 s, or none (MOTOTRBO CPS help; inferred).
const TOT_STEP: u32 = 15;
const TOT_MAX: u32 = 495;
/// The DMR all-call ID.
const ALL_CALL: u32 = 16_777_215;
/// How many names one message lists.
const MAX_LISTED: usize = 8;

// =============================================================================================
// Values of one item, shared with reading
// =============================================================================================

/// CPS identifiers of the items written, by model id.
#[derive(Default)]
pub struct Refs {
    channels: HashMap<Id, u32>,
    contacts: HashMap<Id, u32>,
    rx_lists: HashMap<Id, u32>,
    scan_lists: HashMap<Id, u32>,
}

impl Refs {
    fn map(&self, kind: ItemKind) -> Option<&HashMap<Id, u32>> {
        match kind {
            ItemKind::Channel => Some(&self.channels),
            ItemKind::Talkgroup => Some(&self.contacts),
            ItemKind::TalkgroupList => Some(&self.rx_lists),
            ItemKind::ScanList => Some(&self.scan_lists),
            _ => None,
        }
    }

    pub fn insert(&mut self, kind: ItemKind, id: &Id, cps_id: u32) {
        let map = match kind {
            ItemKind::Channel => &mut self.channels,
            ItemKind::Talkgroup => &mut self.contacts,
            ItemKind::TalkgroupList => &mut self.rx_lists,
            ItemKind::ScanList => &mut self.scan_lists,
            _ => return,
        };
        map.insert(id.clone(), cps_id);
    }

    pub fn get(&self, kind: ItemKind, id: &Id) -> Option<u32> {
        self.map(kind)?.get(id).copied()
    }

    /// The identifiers of the items written, in order; the others are left out.
    pub fn targets(&self, kind: ItemKind, ids: &[Id]) -> Vec<u32> {
        ids.iter().filter_map(|id| self.get(kind, id)).collect()
    }
}

/// The values of a channel as the CPS spells them; `None` for an AM channel. Values the CPS
/// cannot hold are changed to the safest one and reported. `name` is already fitted and escaped.
pub fn channel_out(
    c: &Channel,
    list_id: u32,
    name: String,
    refs: &Refs,
    diags: &mut Diagnostics,
) -> Option<ChannelOut> {
    let mut report = |field: &str, message: String, change: (String, String)| {
        diags.push(
            Diagnostic::new(Code::ValueChanged, message)
                .file(OUTPUT_FILE)
                .item(ItemKind::Channel, c.id.as_str(), &c.name)
                .field(field)
                .change(change.0, change.1),
        );
    };
    let is_dmr = matches!(c.mode, Mode::Dmr(_));
    let mode = match &c.mode {
        Mode::Fm(fm) => ModeOut::Fm(fm_out(fm, &mut report)),
        Mode::Dmr(dmr) => ModeOut::Dmr(DmrOut {
            slot: match dmr.timeslot {
                Timeslot::One => "SLOT1",
                Timeslot::Two => "SLOT2",
            },
            color_code: dmr.color_code.value(),
            contact: dmr
                .talkgroup
                .as_ref()
                .and_then(|id| refs.get(ItemKind::Talkgroup, id)),
            rx_list: dmr
                .talkgroup_list
                .as_ref()
                .and_then(|id| refs.get(ItemKind::TalkgroupList, id)),
        }),
        Mode::Am(_) => return None,
    };

    let power = match c.power {
        // The model leaves it to the radio: never more than the lowest level (reported by the
        // writer, once for all channels).
        Power::Default => "LOWPWR",
        Power::Milliwatts(mw) => {
            let high = match high_power(c.tx_frequency) {
                Power::Milliwatts(high) => high,
                Power::Default => 0,
            };
            let low = match LOW_POWER {
                Power::Milliwatts(low) => low,
                Power::Default => 0,
            };
            // The highest level that does not exceed the request (REQUIREMENTS R-CONV-03).
            let (level, used) = if mw >= high {
                ("HIGHPWR", high)
            } else {
                ("LOWPWR", low)
            };
            if mw != used {
                let requested = Power::Milliwatts(mw);
                let what = if mw < used {
                    format!(
                        "{}, the lowest level, which is more than requested",
                        Power::Milliwatts(used)
                    )
                } else {
                    format!(
                        "{}, the highest level that does not exceed it,",
                        Power::Milliwatts(used)
                    )
                };
                report(
                    "power",
                    format!(
                        "Power {requested} is not an XPR 7550 level on this band; {what} is used"
                    ),
                    (requested.to_string(), Power::Milliwatts(used).to_string()),
                );
            }
            level
        }
    };

    let timeout = match c.tx_timeout {
        Timeout::Default => None,
        Timeout::Off | Timeout::Seconds(0) => Some(0),
        Timeout::Seconds(seconds) => {
            // Shorter is safer: rounded down, at least one step.
            let stepped = (seconds / TOT_STEP * TOT_STEP).clamp(TOT_STEP, TOT_MAX);
            if stepped != seconds {
                report(
                    "tx_timeout",
                    format!(
                        "The transmit timeout of {seconds} s cannot be used: MOTOTRBO timeouts are {TOT_STEP} to {TOT_MAX} s in steps of {TOT_STEP} s; {stepped} s is used"
                    ),
                    (format!("{seconds} s"), format!("{stepped} s")),
                );
            }
            Some(stepped)
        }
    };

    let permit = match (c.tx_permit, is_dmr) {
        (TxPermit::Always, _) => "ALWAYS",
        (TxPermit::ChannelFree, _) => "ONCHNNLFREE",
        (TxPermit::DifferentColorCode, true) => "MTCHCLRCD",
        (other, _) => {
            report(
                "tx_permit",
                format!(
                    "Transmit admit \"{}\" is not available (or not known to plungle) on this channel; \"Channel Free\" is used",
                    permit_words(other)
                ),
                (
                    permit_words(other).to_string(),
                    permit_words(TxPermit::ChannelFree).to_string(),
                ),
            );
            "ONCHNNLFREE"
        }
    };

    let scan_list = c
        .scan
        .scan_list
        .as_ref()
        .and_then(|id| refs.get(ItemKind::ScanList, id));
    Some(ChannelOut {
        list_id,
        name,
        rx: c.rx_frequency,
        tx: c.tx_frequency,
        rx_only: c.rx_only,
        power,
        timeout,
        permit,
        scan_list,
        mode,
    })
}

fn permit_words(permit: TxPermit) -> &'static str {
    match permit {
        TxPermit::Always => "Always",
        TxPermit::ChannelFree => "Channel Free",
        TxPermit::DifferentTone => "Different tone",
        TxPermit::SameColorCode => "Same color code",
        TxPermit::DifferentColorCode => "Different color code",
    }
}

/// Bandwidth, deviation and tones of an FM channel.
fn fm_out(fm: &FmSettings, report: &mut impl FnMut(&str, String, (String, String))) -> FmOut {
    let khz = fm.bandwidth.hz();
    // The narrowest bandwidth that is not narrower than requested, at most 25 kHz.
    let (bandwidth, deviation, used) = match khz {
        0..=12_500 => ("STR_12PT5KHZ", "ID2PT5", 12_500),
        12_501..=20_000 => ("STR_20KHZ", "ID4", 20_000),
        _ => ("STR_25KHZ", "ID5", 25_000),
    };
    if khz != used {
        report(
            "bandwidth",
            format!(
                "Bandwidth {} is not available; {} is used",
                fm.bandwidth,
                Frequency::from_hz(used)
            ),
            (
                fm.bandwidth.to_string(),
                Frequency::from_hz(used).to_string(),
            ),
        );
    }
    let mut tone = |tone: Option<Tone>, field: &str, effect: &str| match tone {
        None => ToneOut::Off,
        Some(Tone::Ctcss(t)) => match records::pl_code(t.decihertz()) {
            Some(code) => ToneOut::Ctcss(t.format_hz(), code),
            None => {
                report(
                    field,
                    format!("CTCSS tone {t} is not one the MOTOTRBO CPS offers; {effect}"),
                    (t.to_string(), "none".to_string()),
                );
                ToneOut::Off
            }
        },
        Some(Tone::Dcs(code)) => {
            let octal = code.octal();
            let digits = octal.trim_start_matches('0');
            let digits = if digits.is_empty() { "0" } else { digits };
            ToneOut::Dcs(digits.to_string(), code.polarity() == DcsPolarity::Inverted)
        }
    };
    let rx_tone = tone(
        fm.rx_tone,
        "rx_tone",
        "the channel receives without a tone (squelch opens for any signal)",
    );
    let tx_tone = tone(
        fm.tx_tone,
        "tx_tone",
        "the channel transmits without a tone",
    );
    FmOut {
        bandwidth,
        deviation,
        rx_tone,
        tx_tone,
    }
}

/// The values of a contact. `name` is already fitted and escaped.
pub fn contact_out(t: &Talkgroup, let_id: u32, name: String) -> ContactOut {
    ContactOut {
        let_id,
        name,
        number: t.number.value(),
        call_type: t.call_type,
        alert: t.alert,
    }
}

// =============================================================================================
// The writer
// =============================================================================================

pub fn generate(codeplug: &Codeplug, diags: &mut Diagnostics) -> Result<FileSet, Fatal> {
    let defaults = Defaults::load()?;
    let own = codeplug.extras.get(DRIVER_ID);
    let (text, pool_position, from_sample) = match own.and_then(|o| o.get(KEY_DOCUMENT)) {
        Some(text) => (text.clone(), pool_position(own), false),
        None => {
            let sample = read::read(TEMPLATE, "sample", &mut Diagnostics::new())?;
            let own = sample.extras.get(DRIVER_ID);
            let text = own
                .and_then(|o| o.get(KEY_DOCUMENT))
                .cloned()
                .unwrap_or_default();
            (text, pool_position(own), true)
        }
    };
    let xml = replace_noncharacters(&text);
    let doc = parse_xml(&xml).map_err(|e| {
        Diagnostic::new(
            Code::WrongFormat,
            format!("The MOTOTRBO codeplug kept in this codeplug's extras (\"{KEY_DOCUMENT}\") is damaged: {e}"),
        )
        .help("Read the radio's codeplug into plungle again.")
    })?;
    let root = doc.root_element();
    let version = root.attribute("VERSION").unwrap_or("(none)");
    if !root.has_tag_name("LTD_CODEPLUG") || !VERIFIED_VERSIONS.contains(&version) {
        return Err(Diagnostic::new(
            Code::WrongFormat,
            format!(
                "plungle writes MOTOTRBO codeplug version {} only; this codeplug has version {version}",
                VERIFIED_VERSIONS.join(", ")
            ),
        )
        .help("Send the decrypted codeplug to plungle's developers so the version can be checked.")
        .into());
    }
    if from_sample {
        diags.push(
            Diagnostic::new(
                Code::DefaultApplied,
                "The source was not a MOTOTRBO codeplug, so the radio settings (model, band, \
                 serial number, buttons, ...) were taken from plungle's sample codeplug, an \
                 XPR 7550 for 403-512 MHz",
            )
            .help("To keep your radio's own settings, read its decrypted codeplug into plungle and merge the channels into it (plungle merge), then write that. Check every setting in the CPS before writing to a radio."),
        );
    }
    let mut writer = Writer {
        cp: codeplug,
        src: &text,
        doc: &doc,
        diags,
        defaults,
        nl: xml::newline(&text),
        refs: Refs::default(),
        unusable: Vec::new(),
        splices: Vec::new(),
        rebuilt: HashSet::new(),
        written: HashMap::new(),
        existing: HashMap::new(),
        from_sample,
    };
    writer.write(pool_position)?;
    let Writer { splices, .. } = writer;
    let output = xml::apply(&text, splices);
    // A last check that the result is a document the CPS can read.
    if let Err(e) = parse_xml(&replace_noncharacters(&output)) {
        return Err(Diagnostic::new(
            Code::WrongFormat,
            format!("The written codeplug would not be valid XML ({e}); nothing was written"),
        )
        .help("Driver-specific settings in the plungle JSON may have been edited by hand. Otherwise, please report this bug.")
        .into());
    }
    let mut files = FileSet::new();
    files.put(OUTPUT_FILE, output.into_bytes());
    Ok(files)
}

fn pool_position(own: Option<&BTreeMap<String, String>>) -> usize {
    own.and_then(|o| o.get(KEY_POOL_POSITION))
        .and_then(|p| p.parse().ok())
        .unwrap_or(0)
}

/// A channel that will be written.
struct Planned<'a> {
    channel: &'a Channel,
    name: String,
    list_id: u32,
    /// Changed for an RX-only channel whose transmit frequency the radio cannot use.
    tx: Frequency,
}

/// A list of the model: id, name, members and extras.
type ListItem<'a> = (&'a Id, &'a str, &'a [Id], &'a crate::model::Extras);

/// A list that will be written: its values, and its kept differences.
struct PlannedList<'a> {
    out: ListOut,
    kept: Option<&'a BTreeMap<String, String>>,
    restore_members: bool,
}

struct Writer<'a, 'd, 'input> {
    cp: &'a Codeplug,
    src: &'a str,
    doc: &'d Document<'input>,
    diags: &'a mut Diagnostics,
    defaults: Defaults,
    nl: &'static str,
    refs: Refs,
    /// Kept keys that could not be used (`item: key`).
    unusable: Vec<String>,
    splices: Vec<Splice>,
    /// Containers rewritten as a whole.
    rebuilt: HashSet<NodeId>,
    /// Identifiers in the output by record kind (`TypeID`), for references elsewhere: those
    /// written, and those of records plungle does not read, which stay.
    written: HashMap<&'static str, Vec<u32>>,
    existing: HashMap<&'static str, Vec<u32>>,
    from_sample: bool,
}

impl<'a, 'd, 'input> Writer<'a, 'd, 'input> {
    fn write(&mut self, pool_position: usize) -> Result<(), Fatal> {
        let app = self
            .doc
            .root_element()
            .children()
            .find(|n| n.has_tag_name(APP_PARTITION))
            .ok_or_else(|| damaged(APP_PARTITION))?;
        let channel_group = find(app, CHANNEL_GROUP).ok_or_else(|| damaged(CHANNEL_GROUP))?;
        let contact_list = find(app, CONTACT_LIST).ok_or_else(|| damaged(CONTACT_LIST))?;
        let channels = self.plan_channels(channel_group);
        let contact_list_id = id_attr(contact_list, "ListID").unwrap_or(0);
        let contacts = self.plan_contacts(contact_list);
        let rx_lists = self.plan_rx_lists(app)?;
        let scan_lists = self.plan_scan_lists(app)?;

        // Records, in the order their references need.
        let mut channel_xml = Vec::new();
        for p in &channels {
            if let Some(text) = self.channel_xml(p, channel_group) {
                channel_xml.push(text);
            }
        }
        let mut contact_xml = Vec::new();
        for (t, name, let_id) in &contacts {
            contact_xml.push(self.contact_xml(
                t,
                name.clone(),
                *let_id,
                contact_list_id,
                contact_list,
            ));
        }
        self.rebuild(channel_group, channel_xml);
        let contact_ids: Vec<u32> = contacts.iter().map(|(_, _, id)| *id).collect();
        self.rebuild_contacts(contact_list, contact_xml, &contact_ids);
        let (rx_default, scan_default) = (
            self.defaults.rx_list.clone(),
            self.defaults.scan_list.clone(),
        );
        self.rebuild_lists(app, &RX_LISTS, &rx_default, rx_lists)?;
        self.rebuild_lists(app, &SCAN_LISTS, &scan_default, scan_lists)?;
        self.write_zones(app, &channels, pool_position)?;
        self.write_radio_id(app);
        self.remap_references();
        self.report_unusable();
        Ok(())
    }

    // --- diagnostics ---------------------------------------------------------------------------

    fn push(&mut self, d: Diagnostic) {
        self.diags.push(d.file(OUTPUT_FILE));
    }

    fn over_limit(&mut self, kind: ItemKind, dropped: Vec<String>, max: usize) {
        if dropped.is_empty() {
            return;
        }
        let noun = kind.noun();
        self.push(
            Diagnostic::new(
                Code::ItemDropped,
                format!(
                    "The XPR 7550 holds at most {max} {noun}s; the last {} were left out: {}",
                    dropped.len(),
                    list_some(&dropped)
                ),
            )
            .help(format!(
                "Remove {noun}s you do not need, or split the codeplug into several. The first {max} (in list order) were written."
            )),
        );
    }

    /// Makes a name fit: control characters replaced, an empty name filled in, cut to 16
    /// characters; each change is reported. Returns it escaped for the document.
    fn fit_name(&mut self, kind: ItemKind, id: &Id, original: &str, position: usize) -> String {
        let max = 16;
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
            self.push(report(
                Code::NameRenamed,
                format!("The {noun} name contains line breaks or control characters; they were replaced with spaces"),
                &name,
            ));
        }
        if name.trim().is_empty() {
            let fallback = format!("{} {}", capitalize(noun), position + 1);
            self.push(report(
                Code::NameRenamed,
                format!("A {noun} has no name; it is called \"{fallback}\" in the output"),
                &fallback,
            ));
            name = fallback;
        }
        if name.chars().count() > max {
            let short: String = name.chars().take(max).collect();
            self.push(
                report(
                    Code::NameTruncated,
                    format!("The {noun} name is longer than the {max} characters the CPS allows; it was shortened"),
                    &short,
                )
                .help(format!("Give the {noun} a shorter name to choose the wording yourself.")),
            );
            name = short;
        }
        xml::escape(&name)
    }

    /// The members of a list that are written: references to items not written, and members
    /// over `max`, are reported and left out.
    fn members(
        &mut self,
        kind: ItemKind,
        owner: (&Id, &str),
        members: &[Id],
        member_kind: ItemKind,
        max: usize,
    ) -> Vec<u32> {
        let names = self.cp.names();
        let name = |id: &Id| {
            names
                .name(member_kind, id)
                .unwrap_or(id.as_str())
                .to_string()
        };
        let mut written = Vec::new();
        let mut missing = Vec::new();
        let mut overflow = Vec::new();
        for member in members {
            match self.refs.get(member_kind, member) {
                None => missing.push(name(member)),
                Some(_) if written.len() >= max => overflow.push(name(member)),
                Some(cps_id) => written.push(cps_id),
            }
        }
        let (noun, member_noun) = (kind.noun(), member_kind.noun());
        if !missing.is_empty() {
            self.push(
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
        if !overflow.is_empty() {
            self.push(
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

    /// Kept differences that could not be used, for one message at the end.
    fn note_unusable(&mut self, item: &str, keys: Vec<String>) {
        self.unusable
            .extend(keys.into_iter().map(|key| format!("{item}: {key}")));
    }

    fn report_unusable(&mut self) {
        if self.unusable.is_empty() {
            return;
        }
        let keys = std::mem::take(&mut self.unusable);
        self.push(
            Diagnostic::new(
                Code::DataNotWritten,
                format!(
                    "{} kept MOTOTRBO setting(s) are damaged and were not written; plungle's defaults were used: {}",
                    keys.len(),
                    list_some(&keys)
                ),
            )
            .help("They were probably edited by hand in the plungle JSON file."),
        );
    }

    // --- channels ------------------------------------------------------------------------------

    /// The radio's bands, from the codeplug (`RS_BANDMINFREQ`/`RS_BANDMAXFREQ`, and 2-4).
    fn bands(&self) -> Vec<(Frequency, Frequency)> {
        let text = |name: &str| {
            self.doc
                .descendants()
                .find(|n| n.has_tag_name(name) && n.attribute("Applicable") != Some("NA"))
                .and_then(|n| n.text())
                .and_then(|t| Frequency::parse_mhz(t.trim()).ok())
        };
        let mut bands = Vec::new();
        for suffix in ["", "2", "3", "4"] {
            if let (Some(low), Some(high)) = (
                text(&format!("RS_BANDMINFREQ{suffix}")),
                text(&format!("RS_BANDMAXFREQ{suffix}")),
            ) && low < high
            {
                bands.push((low, high));
            }
        }
        bands
    }

    fn plan_channels(&mut self, group: Node) -> Vec<Planned<'a>> {
        let bands = self.bands();
        let in_band =
            |f: Frequency| bands.is_empty() || bands.iter().any(|(lo, hi)| *lo <= f && f <= *hi);
        let band_text = bands
            .iter()
            .map(|(lo, hi)| format!("{}-{} MHz", lo.format_mhz(3), hi.format_mhz(3)))
            .collect::<Vec<_>>()
            .join(", ");
        let mut writable = Vec::new();
        let mut default_power = Vec::new();
        let mut not_written = Vec::new();
        let cp = self.cp;
        for c in &cp.channels {
            let problem = if matches!(c.mode, Mode::Am(_)) {
                Some("is an AM channel; MOTOTRBO radios have FM and DMR channels only".to_string())
            } else if !in_band(c.rx_frequency) {
                Some(format!(
                    "receives on {}, outside the radio's band ({band_text})",
                    c.rx_frequency
                ))
            } else if !c.rx_only && !in_band(c.tx_frequency) {
                Some(format!(
                    "transmits on {}, outside the radio's band ({band_text})",
                    c.tx_frequency
                ))
            } else {
                None
            };
            if let Some(problem) = problem {
                self.push(
                    Diagnostic::new(
                        Code::ItemDropped,
                        format!("Channel \"{}\" {problem}, so it was left out", c.name),
                    )
                    .item(ItemKind::Channel, c.id.as_str(), &c.name)
                    .help("A MOTOTRBO radio works in one band, set in its codeplug. Write the channel to a radio for that band."),
                );
                continue;
            }
            let mut tx = c.tx_frequency;
            if c.rx_only && !in_band(tx) {
                tx = c.rx_frequency;
                self.push(
                    Diagnostic::new(
                        Code::ValueChanged,
                        format!("Receive-only channel \"{}\" has a transmit frequency outside the radio's band; the receive frequency is written in its place (the channel never transmits)", c.name),
                    )
                    .item(ItemKind::Channel, c.id.as_str(), &c.name)
                    .field("tx_frequency")
                    .change(c.tx_frequency.to_string(), tx.to_string()),
                );
            }
            if c.power == Power::Default {
                default_power.push(c.name.clone());
            }
            if c.scan.skip_zone || c.scan.skip_all {
                not_written.push(format!("{} (scan skip)", c.name));
            }
            if let Mode::Fm(fm) = &c.mode
                && let Squelch::Percent(_) = fm.squelch
            {
                not_written.push(format!("{} (squelch level)", c.name));
            }
            writable.push((c, tx));
        }
        if !default_power.is_empty() {
            self.push(
                Diagnostic::new(
                    Code::DefaultApplied,
                    format!(
                        "{} channel(s) have no power level; Low (1 W) is used: {}",
                        default_power.len(),
                        list_some(&default_power)
                    ),
                )
                .help("Set the power of these channels to choose High."),
            );
        }
        if !not_written.is_empty() {
            self.push(
                Diagnostic::new(
                    Code::DataNotWritten,
                    format!(
                        "Settings the XPR 7550 has no place for were not written: {}",
                        list_some(&not_written)
                    ),
                )
                .help("MOTOTRBO channels have no scan skip flags (use scan lists) and only Normal or Tight squelch (set in the CPS)."),
            );
        }
        let max = INFO.limits.channels.unwrap_or(usize::MAX);
        let dropped = writable
            .iter()
            .skip(max)
            .map(|(c, _)| c.name.clone())
            .collect();
        self.over_limit(ItemKind::Channel, dropped, max);
        writable.truncate(max);

        // Records plungle does not read (other channel types) stay, with their identifiers.
        let reserved = ids_of(children(group, CHANNEL), "ListID");
        self.existing.insert(CHANNEL, reserved.clone());
        let wanted: Vec<Option<u32>> = writable
            .iter()
            .map(|(c, _)| kept_id(&c.extras, KEY_LIST_ID))
            .collect();
        let ids = assign(&wanted, reserved);
        let mut planned = Vec::new();
        for (i, ((c, tx), list_id)) in writable.into_iter().zip(ids).enumerate() {
            let name = self.fit_name(ItemKind::Channel, &c.id, &c.name, i);
            self.refs.insert(ItemKind::Channel, &c.id, list_id);
            planned.push(Planned {
                channel: c,
                name,
                list_id,
                tx,
            });
        }
        planned
    }

    fn channel_xml(&mut self, p: &Planned, group: Node) -> Option<String> {
        let c = p.channel;
        let mut out = channel_out(c, p.list_id, p.name.clone(), &self.refs, self.diags)?;
        out.tx = p.tx;
        self.dropped_channel_refs(c);
        let mut base = self.defaults.channel(out.personality()).clone();
        if let Some(kept) = c.extras.get(DRIVER_ID) {
            if kept.get(KEY_TYPE).map(String::as_str) == Some(out.personality()) {
                let bad = records::restore(&mut base, kept, "");
                self.note_unusable(&c.name, bad);
            } else if kept.contains_key(KEY_TYPE) {
                self.push(
                    Diagnostic::new(
                        Code::DataNotWritten,
                        format!("Channel \"{}\" changed between analog and digital, so its kept MOTOTRBO settings were not used", c.name),
                    )
                    .item(ItemKind::Channel, c.id.as_str(), &c.name)
                    .help("Check the channel's settings in the CPS."),
                );
            }
        }
        let rec = records::channel_record(&base, &out);
        self.written.entry(CHANNEL).or_default().push(p.list_id);
        Some(rec.render(&child_indent(self.src, group), self.nl))
    }

    /// Reports references of a channel to items that are not written.
    fn dropped_channel_refs(&mut self, c: &Channel) {
        let mut dropped = Vec::new();
        if let Some(id) = &c.scan.scan_list
            && self.refs.get(ItemKind::ScanList, id).is_none()
        {
            dropped.push("scan list");
        }
        if let Mode::Dmr(dmr) = &c.mode {
            if let Some(id) = &dmr.talkgroup
                && self.refs.get(ItemKind::Talkgroup, id).is_none()
            {
                dropped.push("talkgroup");
            }
            if let Some(id) = &dmr.talkgroup_list
                && self.refs.get(ItemKind::TalkgroupList, id).is_none()
            {
                dropped.push("RX group list");
            }
            let first_radio_id = self.cp.radio_ids.first().map(|r| &r.id);
            if dmr.radio_id.is_some() && dmr.radio_id.as_ref() != first_radio_id {
                self.push(
                    Diagnostic::new(
                        Code::DataNotWritten,
                        format!("Channel \"{}\" uses its own radio ID; an XPR 7550 has one radio ID for all channels, so the radio's ID is used", c.name),
                    )
                    .item(ItemKind::Channel, c.id.as_str(), &c.name),
                );
            }
        }
        for what in dropped {
            self.push(
                Diagnostic::new(
                    Code::ReferenceDropped,
                    format!("Channel \"{}\" refers to a {what} that is not in the output; the reference was removed", c.name),
                )
                .item(ItemKind::Channel, c.id.as_str(), &c.name)
                .help("The item was left out of the output (see the other messages)."),
            );
        }
    }

    // --- contacts ------------------------------------------------------------------------------

    /// The contacts written, with their fitted names and `ListLetID`s.
    fn plan_contacts(&mut self, list: Node) -> Vec<(&'a Talkgroup, String, u32)> {
        let max = INFO.limits.talkgroups.unwrap_or(usize::MAX);
        let cp = self.cp;
        let all = &cp.talkgroups;
        let dropped = all.iter().skip(max).map(|t| t.name.clone()).collect();
        self.over_limit(ItemKind::Talkgroup, dropped, max);
        let kept: Vec<&Talkgroup> = all.iter().take(max).collect();
        let reserved = ids_of(children(list, CONTACT), "ListLetID");
        self.existing.insert(CONTACT, reserved.clone());
        let wanted: Vec<Option<u32>> = kept
            .iter()
            .map(|t| kept_id(&t.extras, KEY_LIST_LET_ID))
            .collect();
        let ids = assign(&wanted, reserved);
        let mut planned = Vec::new();
        for (i, (t, let_id)) in kept.into_iter().zip(ids).enumerate() {
            let name = self.fit_name(ItemKind::Talkgroup, &t.id, &t.name, i);
            self.refs.insert(ItemKind::Talkgroup, &t.id, let_id);
            planned.push((t, name, let_id));
        }
        planned
    }

    fn contact_xml(
        &mut self,
        t: &Talkgroup,
        name: String,
        let_id: u32,
        list_id: u32,
        list: Node,
    ) -> String {
        let mut out = contact_out(t, let_id, name);
        if out.call_type == CallType::AllCall && out.number != ALL_CALL {
            self.push(
                Diagnostic::new(
                    Code::ValueChanged,
                    format!(
                        "All call \"{}\" has ID {}; MOTOTRBO all calls use {ALL_CALL}",
                        t.name, out.number
                    ),
                )
                .item(ItemKind::Talkgroup, t.id.as_str(), &t.name)
                .field("number")
                .change(out.number.to_string(), ALL_CALL.to_string()),
            );
            out.number = ALL_CALL;
        }
        let mut base = self.defaults.contact.clone();
        if let Some(kept) = t.extras.get(DRIVER_ID) {
            let bad = records::restore(&mut base, kept, "");
            self.note_unusable(&t.name, bad);
        }
        let rec = records::contact_record(&base, list_id, &out);
        if t.alert && rec.text("DU_RINGTYPE") == Some(NO_RING) {
            self.push(
                Diagnostic::new(
                    Code::DataNotWritten,
                    format!("The call alert of contact \"{}\" was not written: plungle does not know how the CPS stores it yet", t.name),
                )
                .item(ItemKind::Talkgroup, t.id.as_str(), &t.name)
                .help("Set the contact's ring style in the CPS."),
            );
        }
        self.written.entry(CONTACT).or_default().push(let_id);
        rec.render(&child_indent(self.src, list), self.nl)
    }

    /// Rewrites the contact list: its header, the contacts plungle does not read, the contacts
    /// written.
    fn rebuild_contacts(&mut self, list: Node, written: Vec<String>, written_ids: &[u32]) {
        let mut children_xml = Vec::new();
        let mut let_ids = written_ids.to_vec();
        let_ids.extend(ids_of(children(list, CONTACT), "ListLetID"));
        for child in list.children().filter(Node::is_element) {
            if child.has_tag_name("DIGITAL_UCL_DLH_TYPE")
                && let Some(mut header) = Rec::from_node(self.src, child)
            {
                records::clear_dangling_links(&mut header, CONTACT, &let_ids);
                children_xml.push(header.render(&child_indent(self.src, list), self.nl));
            } else {
                children_xml.push(xml::raw(self.src, child).to_string());
            }
        }
        children_xml.extend(written);
        self.splice_container(list, children_xml);
    }

    // --- lists ---------------------------------------------------------------------------------

    fn plan_rx_lists(&mut self, app: Node) -> Result<Vec<PlannedList<'a>>, Fatal> {
        let cp = self.cp;
        let max = INFO.limits.talkgroup_lists.unwrap_or(usize::MAX);
        let per_list = INFO.limits.talkgroups_per_list.unwrap_or(usize::MAX);
        let items = cp
            .talkgroup_lists
            .iter()
            .map(|l| (&l.id, l.name.as_str(), l.talkgroups.as_slice(), &l.extras))
            .collect();
        self.plan_lists(
            app,
            &RX_LISTS,
            (ItemKind::TalkgroupList, ItemKind::Talkgroup),
            items,
            (max, per_list),
            None,
        )
    }

    fn plan_scan_lists(&mut self, app: Node) -> Result<Vec<PlannedList<'a>>, Fatal> {
        let cp = self.cp;
        let max = INFO.limits.scan_lists.unwrap_or(usize::MAX);
        let per_list = INFO.limits.channels_per_scan_list.unwrap_or(usize::MAX);
        let items = cp
            .scan_lists
            .iter()
            .map(|l| (&l.id, l.name.as_str(), l.channels.as_slice(), &l.extras))
            .collect();
        self.plan_lists(
            app,
            &SCAN_LISTS,
            (ItemKind::ScanList, ItemKind::Channel),
            items,
            (max, per_list),
            None,
        )
    }

    /// Plans lists of one kind: limits, names, identifiers of lists and members. For zones,
    /// `pool` is the Channel Pool's members, planned with them.
    fn plan_lists(
        &mut self,
        app: Node,
        kind: &ListKind,
        (item_kind, member_kind): (ItemKind, ItemKind),
        items: Vec<ListItem<'a>>,
        (max, per_list): (usize, usize),
        pool: Option<&mut Vec<(u32, u32)>>,
    ) -> Result<Vec<PlannedList<'a>>, Fatal> {
        let group = find(app, kind.group).ok_or_else(|| damaged(kind.group))?;
        let dropped = items.iter().skip(max).map(|i| i.1.to_string()).collect();
        self.over_limit(item_kind, dropped, max);
        let items: Vec<_> = items.into_iter().take(max).collect();

        // Lists plungle does not read (and the Channel Pool) stay, with their identifiers and
        // their members'.
        let reserved_lists = ids_of(children(group, kind.list), "ListID");
        self.existing.insert(kind.header, reserved_lists.clone());
        let reserved_members: Vec<u32> = children(group, kind.list)
            .into_iter()
            .flat_map(|l| ids_of(children(l, kind.member), "ListLetID"))
            .collect();
        let wanted: Vec<Option<u32>> = items.iter().map(|i| kept_id(i.3, KEY_LIST_ID)).collect();
        let list_ids = assign(&wanted, reserved_lists);

        let mut planned = Vec::new();
        let mut wanted_members = Vec::new();
        let mut targets_per_list = Vec::new();
        for (i, ((id, name, members, extras), list_id)) in items.iter().zip(&list_ids).enumerate() {
            let fitted = self.fit_name(item_kind, id, name, i);
            let targets = self.members(item_kind, (id, name), members, member_kind, per_list);
            let kept = extras.get(DRIVER_ID);
            let kept_members: Option<Vec<u32>> = kept
                .and_then(|k| k.get(KEY_MEMBER_IDS))
                .map(|text| text.split(' ').filter_map(|t| t.parse().ok()).collect());
            let restore_members = kept_members
                .as_ref()
                .is_some_and(|k| k.len() == targets.len());
            for (j, target) in targets.iter().enumerate() {
                let kept_member = kept_members
                    .as_ref()
                    .filter(|_| restore_members)
                    .and_then(|k| k.get(j).copied());
                // Zone members use the channel's identifier (as the CPS does in the fixture).
                let wanted = kept_member.or(
                    if member_kind == ItemKind::Channel && kind.list == ZONES.list {
                        Some(*target)
                    } else {
                        None
                    },
                );
                wanted_members.push(wanted);
            }
            targets_per_list.push(targets);
            planned.push(PlannedList {
                out: ListOut {
                    list_id: *list_id,
                    name: fitted,
                    members: Vec::new(),
                    zone_index: None,
                },
                kept,
                restore_members,
            });
            self.refs.insert(item_kind, id, *list_id);
        }
        let pool_targets: Vec<u32> = pool
            .as_ref()
            .map(|p| p.iter().map(|(_, t)| *t).collect())
            .unwrap_or_default();
        wanted_members.extend(pool_targets.iter().map(|t| Some(*t)));
        let mut member_ids = assign(&wanted_members, reserved_members).into_iter();
        for (p, targets) in planned.iter_mut().zip(targets_per_list) {
            p.out.members = targets
                .into_iter()
                .filter_map(|t| Some((member_ids.next()?, t)))
                .collect();
        }
        if let Some(pool) = pool {
            *pool = pool_targets
                .into_iter()
                .filter_map(|t| Some((member_ids.next()?, t)))
                .collect();
        }
        Ok(planned)
    }

    /// Rewrites a group of lists: the lists written, then the ones plungle does not read.
    fn rebuild_lists(
        &mut self,
        app: Node,
        kind: &ListKind,
        default: &List,
        lists: Vec<PlannedList>,
    ) -> Result<(), Fatal> {
        let group = find(app, kind.group).ok_or_else(|| damaged(kind.group))?;
        let indent = child_indent(self.src, group);
        let mut out = Vec::new();
        for p in &lists {
            out.push(self.list_xml(kind, default, p, &indent));
        }
        for other in children(group, kind.list) {
            out.push(xml::raw(self.src, other).to_string());
        }
        self.splice_container(group, out);
        Ok(())
    }

    fn list_xml(
        &mut self,
        kind: &ListKind,
        default: &List,
        p: &PlannedList,
        indent: &str,
    ) -> String {
        if let Some(kept) = p.kept {
            let mut probe = default.header.clone();
            let bad = records::restore(&mut probe, kept, "");
            self.note_unusable(&p.out.name, bad);
        }
        let list = records::list_record(default, kind, &p.out, p.kept, p.restore_members);
        self.written
            .entry(kind.header)
            .or_default()
            .push(p.out.list_id);
        list.render(indent, self.nl)
    }

    // --- zones and the Channel Pool ------------------------------------------------------------

    fn write_zones(
        &mut self,
        app: Node,
        channels: &[Planned],
        pool_position: usize,
    ) -> Result<(), Fatal> {
        let cp = self.cp;
        let group = find(app, ZONES.group).ok_or_else(|| damaged(ZONES.group))?;
        let pool_node = children(group, ZONES.list)
            .into_iter()
            .find(|n| is_pool(*n));
        // Channels in no zone go into the Channel Pool, as far as it holds them.
        let in_zone: HashSet<&Id> = cp.zones.iter().flat_map(|z| &z.channels).collect();
        let loose: Vec<&Planned> = channels
            .iter()
            .filter(|p| !in_zone.contains(&p.channel.id))
            .collect();
        let mut pool = Vec::new();
        if let Some(node) = pool_node {
            let pool_max = find(node, "ZP_LEQMAX")
                .and_then(|n| n.text())
                .and_then(|t| t.trim().parse().ok())
                .unwrap_or(160);
            let names: Vec<String> = loose
                .iter()
                .skip(pool_max)
                .map(|p| p.channel.name.clone())
                .collect();
            if !names.is_empty() {
                self.push(
                    Diagnostic::new(
                        Code::ReferenceDropped,
                        format!(
                            "{} channel(s) are in no zone and the Channel Pool is full ({pool_max}); they cannot be selected on the radio: {}",
                            names.len(),
                            list_some(&names)
                        ),
                    )
                    .help("Put these channels into zones."),
                );
            }
            pool = loose
                .iter()
                .take(pool_max)
                .map(|p| (0, p.list_id))
                .collect();
        }

        let max = INFO.limits.zones.unwrap_or(usize::MAX);
        let per_zone = INFO.limits.channels_per_zone.unwrap_or(usize::MAX);
        let items = cp
            .zones
            .iter()
            .map(|z| (&z.id, z.name.as_str(), z.channels.as_slice(), &z.extras))
            .collect();
        let mut zones = self.plan_lists(
            app,
            &ZONES,
            (ItemKind::Zone, ItemKind::Channel),
            items,
            (max, per_zone),
            Some(&mut pool),
        )?;

        // `ZP_ZI` numbers the zones from 1 in document order, the Channel Pool included.
        let at = pool_position.min(zones.len());
        for (i, zone) in zones.iter_mut().enumerate() {
            let after_pool = pool_node.is_some() && i >= at;
            zone.out.zone_index = Some(i + 1 + usize::from(after_pool));
        }
        let indent = child_indent(self.src, group);
        let default = self.defaults.zone.clone();
        let mut all = Vec::new();
        for zone in &zones {
            all.push(self.list_xml(&ZONES, &default, zone, &indent));
        }
        if let Some(node) = pool_node {
            let text = self.pool_xml(node, &pool, at + 1, &indent);
            all.insert(at, text);
        }
        for other in children(group, ZONES.list) {
            if !is_pool(other) {
                all.push(xml::raw(self.src, other).to_string());
            }
        }
        self.splice_container(group, all);
        Ok(())
    }

    /// The Channel Pool with its new members (`(ListLetID, channel ListID)`).
    fn pool_xml(&mut self, node: Node, pool: &[(u32, u32)], index: usize, indent: &str) -> String {
        let Some(mut list) = List::from_node(self.src, node) else {
            return xml::raw(self.src, node).to_string();
        };
        let list_id = id_attr(node, "ListID").unwrap_or(0);
        list.header.set_text("ZP_ZI", index.to_string());
        list.members = self.pool_members(list_id, pool);
        let let_ids: Vec<u32> = pool.iter().map(|(id, _)| *id).collect();
        records::clear_dangling_links(&mut list.header, ZONES.member, &let_ids);
        list.render(indent, self.nl)
    }

    fn pool_members(&self, list_id: u32, pool: &[(u32, u32)]) -> Vec<Rec> {
        let Some(default) = self.defaults.zone.members.first() else {
            return Vec::new();
        };
        pool.iter()
            .map(|(let_id, channel)| {
                let mut member = default.with_ids(&list_id.to_string(), &let_id.to_string());
                member.set_ref(ZONES.member_ref, Some((CHANNEL, *channel)), 0);
                member
            })
            .collect()
    }

    // --- radio ID, references, containers ------------------------------------------------------

    fn write_radio_id(&mut self, app: Node) {
        let Some(config) = find(app, RADIO_CONFIG) else {
            return;
        };
        let cp = self.cp;
        let Some(radio) = cp.radio_ids.first() else {
            if self.from_sample {
                self.push(
                    Diagnostic::new(
                        Code::DefaultApplied,
                        "The codeplug has no radio ID; the sample codeplug's ID (8765) is used",
                    )
                    .help("Set your own DMR ID in the CPS, or add a radio ID to the codeplug."),
                );
            }
            return;
        };
        if cp.radio_ids.len() > 1 {
            let names: Vec<String> = cp
                .radio_ids
                .iter()
                .skip(1)
                .map(|r| r.name.clone())
                .collect();
            self.push(Diagnostic::new(
                Code::DataNotWritten,
                format!(
                    "An XPR 7550 has one radio ID; \"{}\" was written, the others were not: {}",
                    radio.name,
                    list_some(&names)
                ),
            ));
        }
        let name = self.fit_name(ItemKind::RadioId, &radio.id, &radio.name, 0);
        self.set_field(config, "RC_SUBSCRIBERID", radio.number.value().to_string());
        self.set_field(config, "RC_RADIOALIAS", name);
    }

    /// Replaces the text of a one-line field of `record`.
    fn set_field(&mut self, record: Node, name: &str, text: String) {
        let Some(node) = record.children().find(|n| n.has_tag_name(name)) else {
            return;
        };
        if let Some(mut element) = Element::parse(xml::raw(self.src, node)) {
            element.text = Some(text);
            self.splices.push(Splice {
                range: node.range(),
                text: element.to_xml(),
            });
        }
    }

    /// Other settings refer to written records too (One Touch Call buttons to contacts). A
    /// reference to a record that is no longer there is pointed at the first one written.
    fn remap_references(&mut self) {
        let mut changed: BTreeMap<&str, usize> = BTreeMap::new();
        let mut fixes = Vec::new();
        for node in self.doc.descendants().filter(Node::is_element) {
            let Some(kind) = node.attribute("TypeID") else {
                continue;
            };
            let Some((&kind, ids)) = self.written.get_key_value(kind) else {
                continue;
            };
            let Some(current) = node.text().and_then(|t| t.trim().parse::<u32>().ok()) else {
                continue;
            };
            let exists = ids.contains(&current)
                || self
                    .existing
                    .get(kind)
                    .is_some_and(|e| e.contains(&current));
            if exists || node.ancestors().any(|a| self.rebuilt.contains(&a.id())) {
                continue;
            }
            let Some(first) = ids.first() else {
                continue;
            };
            fixes.push((node, *first));
            *changed.entry(kind).or_default() += 1;
        }
        for (node, target) in fixes {
            let id_field = format!("{}ID", node.tag_name().name());
            self.set_text_of(node, target.to_string());
            if let Some(parent) = node.parent() {
                self.set_field(parent, &id_field, target.to_string());
            }
        }
        for (kind, count) in changed {
            let noun = match kind {
                CHANNEL => "channel",
                CONTACT => "contact",
                _ => "list",
            };
            self.push(
                Diagnostic::new(
                    Code::ValueChanged,
                    format!("{count} setting(s) elsewhere in the codeplug (for example One Touch Call buttons) referred to a {noun} that is not written; they now refer to the first {noun}"),
                )
                .help("Check these settings in the CPS."),
            );
        }
    }

    fn set_text_of(&mut self, node: Node, text: String) {
        if let Some(mut element) = Element::parse(xml::raw(self.src, node)) {
            element.text = Some(text);
            self.splices.push(Splice {
                range: node.range(),
                text: element.to_xml(),
            });
        }
    }

    /// Rewrites a group of records: the ones written, then the ones plungle does not read.
    fn rebuild(&mut self, group: Node, written: Vec<String>) {
        let mut all = written;
        for child in group.children().filter(Node::is_element) {
            all.push(xml::raw(self.src, child).to_string());
        }
        self.splice_container(group, all);
    }

    fn splice_container(&mut self, node: Node, children: Vec<String>) {
        self.rebuilt.insert(node.id());
        if let Some(splice) = xml::rebuild_container(self.src, node, &children, self.nl) {
            self.splices.push(splice);
        }
    }
}

// =============================================================================================
// Helpers
// =============================================================================================

fn damaged(what: &str) -> Fatal {
    Diagnostic::new(
        Code::WrongFormat,
        format!("The MOTOTRBO codeplug has no {what}; it cannot be written"),
    )
    .help("Read the radio's codeplug into plungle again.")
    .into()
}

/// The first element named `name` below `node`.
fn find<'d, 'input>(node: Node<'d, 'input>, name: &str) -> Option<Node<'d, 'input>> {
    node.descendants().find(|n| n.has_tag_name(name))
}

/// The direct children of `node` named `name`.
fn children<'d, 'input>(node: Node<'d, 'input>, name: &str) -> Vec<Node<'d, 'input>> {
    node.children().filter(|n| n.has_tag_name(name)).collect()
}

fn id_attr(node: Node, attr: &str) -> Option<u32> {
    node.attribute(attr)?.trim().parse().ok()
}

fn ids_of(nodes: Vec<Node>, attr: &str) -> Vec<u32> {
    nodes.into_iter().filter_map(|n| id_attr(n, attr)).collect()
}

/// Whether a zone list is the Channel Pool (`ZP_ZONETYPE` 0).
fn is_pool(list: Node) -> bool {
    list.children()
        .find(|n| n.has_tag_name(ZONES.header))
        .and_then(|h| h.children().find(|n| n.has_tag_name("ZP_ZONETYPE")))
        .and_then(|n| n.text())
        == Some("0")
}

fn kept_id(extras: &crate::model::Extras, key: &str) -> Option<u32> {
    extras.get(DRIVER_ID)?.get(key)?.parse().ok()
}

/// Identifiers for records: the wanted one if it is still free, else the lowest free one.
fn assign(wanted: &[Option<u32>], reserved: Vec<u32>) -> Vec<u32> {
    let mut used: BTreeSet<u32> = reserved.into_iter().collect();
    let firsts: Vec<Option<u32>> = wanted
        .iter()
        .map(|w| w.filter(|id| used.insert(*id)))
        .collect();
    let mut next = 0;
    let mut ids = Vec::new();
    for slot in firsts {
        let id = match slot {
            Some(id) => id,
            None => {
                while used.contains(&next) {
                    next += 1;
                }
                used.insert(next);
                next
            }
        };
        ids.push(id);
    }
    ids
}

/// The indentation of the children of `node`.
fn child_indent(src: &str, node: Node) -> String {
    format!("{}  ", xml::line_indent(src, node.range().start))
}

fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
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
