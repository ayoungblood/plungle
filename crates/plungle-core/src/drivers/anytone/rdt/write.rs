//! Writing the shared model as an `.rdt` file.
//!
//! Every record starts from bytes plungle keeps: the item's own (extras written when the file was
//! read) or, for an item from elsewhere, the template's. Only the fields the model holds are then
//! set, so a file read and written by the same driver comes out unchanged.

use std::collections::{BTreeMap, HashMap};

use super::layout::{
    self, CHANNEL_FIXED, ChannelRecord, FIRST_VFO_SLOT, NAME_LEN, RadioIdRecord, RdtFile,
    RxGroupRecord, ScanListRecord, ScanMember, TALKGROUP_STRINGS, TalkgroupRecord, ZoneRecord,
};
use super::read::{
    CUSTOM_INDEX, DCS_INVERTED, FLAG_ALERT, FLAG_TYPE_MASK, NO_SCAN_LIST, POWER_LEVELS, TONE_CTCSS,
    TONE_DCS, TONE_OFF, at, byte, channel_type_byte, ctcss_list, default_record, talkgroup_flags,
    template_scan_settings,
};
use super::{
    KEY_FILE_NAME, KEY_FLAGS, KEY_HIDE, KEY_MID, KEY_RECORD, KEY_REST, KEY_SCAN_SETTINGS,
    KEY_SECTION_A, KEY_SETTINGS, KEY_SLOT, KEY_TALKGROUP_END, KEY_VFO, KEY_ZONE_A, KEY_ZONE_B,
    Model, unhex,
};
use crate::diagnostics::{Code, Diagnostic, Diagnostics, Fatal, ItemKind};
use crate::drivers::anytone::vocab::{self, ChannelType};
use crate::drivers::anytone::{
    FREQUENCY_RANGES, MAX_CHANNELS, MAX_CHANNELS_PER_SCAN_LIST, MAX_CHANNELS_PER_ZONE, MAX_NAME,
    MAX_RADIO_IDS, MAX_RX_GROUPS, MAX_SCAN_LISTS, MAX_TALKGROUPS, MAX_TALKGROUPS_PER_RX_GROUP,
    MAX_ZONES,
};
use crate::model::{Channel, Codeplug, DmrSettings, Extras, FmSettings, Id, Mode, TxPermit};
use crate::package::FileSet;
use crate::text::{self, TextEncoding};
use crate::values::{Frequency, Power, Squelch, Timeout, Tone};

const DEFAULT_FILE_NAME: &str = "codeplug.rdt";

pub(super) fn write_file(
    model: &Model,
    codeplug: &Codeplug,
    diags: &mut Diagnostics,
) -> Result<FileSet, Fatal> {
    // The template is one of plungle's fixtures, so this only fails if the build is broken.
    let template = layout::parse(model.template, &model.layout).map_err(|_| {
        Fatal::from(Diagnostic::new(
            Code::WrongFormat,
            format!(
                "plungle's sample file for {} could not be read",
                model.model_name
            ),
        ))
    })?;
    let own = codeplug.extras.get(model.info.id);
    let mut file = base_file(model, own, &template, diags);
    let mut out = Out {
        model,
        codeplug,
        own_key: model.info.id,
        diags,
    };

    // Talkgroups, radio IDs and lists are referred to by position, so plan them first.
    let talkgroups = out.talkgroups();
    let talkgroup_index: HashMap<&Id, usize> = codeplug
        .talkgroups
        .iter()
        .take(talkgroups.len())
        .enumerate()
        .map(|(i, t)| (&t.id, i))
        .collect();
    file.talkgroups = talkgroups;
    file.radio_ids = out.radio_ids();
    let radio_index = positions(
        codeplug.radio_ids.iter().map(|r| &r.id),
        file.radio_ids.len(),
    );
    file.rx_groups = out.rx_groups(&talkgroup_index);
    let rx_group_index = positions(
        codeplug.talkgroup_lists.iter().map(|l| &l.id),
        file.rx_groups.len(),
    );
    let scan_count = codeplug.scan_lists.len().min(MAX_SCAN_LISTS);
    let scan_index = positions(codeplug.scan_lists.iter().map(|l| &l.id), scan_count);

    let refs = Refs {
        talkgroups: &talkgroup_index,
        radio_ids: &radio_index,
        rx_groups: &rx_group_index,
        scan_lists: &scan_index,
        rx_group_members: &file.rx_groups,
    };
    let (channels, slots) = out.channels(&refs);
    file.zones = out.zones(&slots);
    file.scan_lists = out.scan_lists(&slots, &file.zones, &template);
    // The VFO records come last.
    let vfos = std::mem::take(&mut file.channels);
    file.channels = channels;
    file.channels.extend(vfos);

    let name = own
        .and_then(|o| o.get(KEY_FILE_NAME))
        .map_or(DEFAULT_FILE_NAME, String::as_str);
    let mut files = FileSet::new();
    files.put(name, layout::serialize(model.tag, &file, &model.layout));
    Ok(files)
}

/// Positions of the first `count` items, by id.
fn positions<'a>(ids: impl Iterator<Item = &'a Id>, count: usize) -> HashMap<&'a Id, usize> {
    ids.take(count).enumerate().map(|(i, id)| (id, i)).collect()
}

/// The parts plungle does not model: kept from the source file if it was this driver's, else
/// the template's. The lists are left empty (the VFO channels are in `channels`).
fn base_file(
    model: &Model,
    own: Option<&BTreeMap<String, String>>,
    template: &RdtFile,
    diags: &mut Diagnostics,
) -> RdtFile {
    let kept = |key: &str| own.and_then(|o| o.get(key)).and_then(|v| unhex(v));
    let has_own = own.is_some_and(|o| o.contains_key(KEY_SETTINGS));
    let mut file = RdtFile {
        settings: template.settings.clone(),
        // Section A is not understood; it is left empty in a new file.
        section_a: vec![0],
        channels: template
            .channels
            .iter()
            .filter(|c| c.slot() >= FIRST_VFO_SLOT)
            .cloned()
            .collect(),
        radio_ids: Vec::new(),
        zones: Vec::new(),
        scan_lists: Vec::new(),
        talkgroups: Vec::new(),
        talkgroup_end: 0,
        mid: template.mid.clone(),
        rx_groups: Vec::new(),
        rest: template.rest.clone(),
    };
    if !has_own {
        diags.push(
            Diagnostic::new(
                Code::DefaultApplied,
                format!(
                    "The source was not a {} .rdt file, so the radio settings (Optional Setting, APRS, digital and analog extras, ...) were taken from plungle's sample codeplug",
                    model.model_name
                ),
            )
            .help("Open the file in the Anytone CPS and review the settings before writing it to the radio, or set the channels up in your own codeplug from plungle's CSV output (anytone_x78). plungle's .rdt output has not yet been tested in the CPS."),
        );
        return file;
    }
    let mut missing: Vec<&str> = Vec::new();
    let mut take = |key: &'static str, target: &mut Vec<u8>| match kept(key) {
        Some(bytes) => *target = bytes,
        None => missing.push(key),
    };
    take(KEY_SETTINGS, &mut file.settings);
    take(KEY_SECTION_A, &mut file.section_a);
    take(KEY_MID, &mut file.mid);
    take(KEY_REST, &mut file.rest);
    if file.mid.len() != model.layout.mid_len {
        missing.push(KEY_MID);
        file.mid = template.mid.clone();
    }
    if let Some(text) = own.and_then(|o| o.get(KEY_VFO)) {
        match vfo_records(text, model) {
            Some(records) => file.channels = records,
            None => missing.push(KEY_VFO),
        }
    }
    if let Some(end) = own.and_then(|o| o.get(KEY_TALKGROUP_END)) {
        match end.parse() {
            Ok(value) => file.talkgroup_end = value,
            Err(_) => missing.push(KEY_TALKGROUP_END),
        }
    }
    if !missing.is_empty() {
        diags.push(
            Diagnostic::new(
                Code::DefaultApplied,
                format!(
                    "Kept file data ({}) was missing or damaged; plungle's sample codeplug was used for it",
                    missing.join(", ")
                ),
            )
            .help("Review the radio settings in the CPS before writing the file to the radio."),
        );
    }
    file
}

/// VFO records from their kept text (see [`super::read::vfo_text`]).
fn vfo_records(text: &str, model: &Model) -> Option<Vec<ChannelRecord>> {
    text.split(',')
        .map(|part| {
            let (record, name) = part.split_once('/')?;
            let record = unhex(record)?;
            if record.len() != CHANNEL_FIXED + model.layout.channel_tail {
                return None;
            }
            let (fixed, tail) = record.split_at(CHANNEL_FIXED);
            Some(ChannelRecord {
                fixed: fixed.to_vec(),
                name: unhex(name)?,
                tail: tail.to_vec(),
            })
        })
        .collect()
}

/// Where references go: item id to position.
struct Refs<'a> {
    talkgroups: &'a HashMap<&'a Id, usize>,
    radio_ids: &'a HashMap<&'a Id, usize>,
    rx_groups: &'a HashMap<&'a Id, usize>,
    scan_lists: &'a HashMap<&'a Id, usize>,
    /// The written RX group lists, for a contact taken from one.
    rx_group_members: &'a [RxGroupRecord],
}

struct Out<'a> {
    model: &'a Model,
    codeplug: &'a Codeplug,
    own_key: &'a str,
    diags: &'a mut Diagnostics,
}

impl Out<'_> {
    fn kept<'e>(&self, extras: &'e Extras, key: &str) -> Option<&'e String> {
        extras.get(self.own_key).and_then(|o| o.get(key))
    }

    /// Reports items beyond `max` that are left out.
    fn over_limit(&mut self, kind: ItemKind, names: Vec<&str>, max: usize) {
        if names.is_empty() {
            return;
        }
        let noun = kind.noun();
        self.diags.push(
            Diagnostic::new(
                Code::ItemDropped,
                format!(
                    "The radio holds at most {max} {noun}s; the last {} were left out: {}",
                    names.len(),
                    list_some(&names)
                ),
            )
            .help(format!(
                "Remove {noun}s you do not need. The first {max} (in list order) were written."
            )),
        );
    }

    /// Makes a name fit: no control characters, not empty, characters the file can hold (only
    /// ASCII if `ascii`), at most 16 characters. Each change is reported.
    fn name(
        &mut self,
        kind: ItemKind,
        id: &Id,
        original: &str,
        position: usize,
        ascii: bool,
    ) -> Vec<u8> {
        let noun = kind.noun();
        let report = |code: Code, message: String, after: &str| {
            Diagnostic::new(code, message)
                .item(kind, id.as_str(), original)
                .field("name")
                .change(original, after)
        };
        let mut name: String = original
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        if name.trim().is_empty() {
            name = format!("{noun} {}", position + 1);
            self.diags.push(report(
                Code::NameRenamed,
                format!("A {noun} has no name; it is called \"{name}\" in the output"),
                &name,
            ));
        }
        let fitted = if ascii {
            text::fit_to_encoding(&name, TextEncoding::WINDOWS_1252)
                .unwrap_or_else(|| name.clone())
                .chars()
                .map(|c| if c.is_ascii() { c } else { '?' })
                .collect()
        } else {
            text::fit_to_encoding(&name, TextEncoding::WINDOWS_1252).unwrap_or_else(|| name.clone())
        };
        if fitted != name {
            let what = if ascii { "plain ASCII" } else { "Windows-1252" };
            self.diags.push(
                report(
                    Code::EncodeReplaced,
                    format!("The {noun} name has characters the file cannot store ({what}); they were replaced"),
                    &fitted,
                )
                .help("Use plain letters and digits if you want the name kept exactly."),
            );
            name = fitted;
        }
        if name.chars().count() > MAX_NAME {
            let short: String = name.chars().take(MAX_NAME).collect();
            self.diags.push(
                report(
                    Code::NameTruncated,
                    format!("The {noun} name is longer than the {MAX_NAME} characters the radio allows; it was shortened"),
                    &short,
                )
                .help(format!("Give the {noun} a shorter name to choose the wording yourself.")),
            );
            name = short;
        }
        let (bytes, _, _) = encoding_rs::WINDOWS_1252.encode(&name);
        bytes.iter().take(NAME_LEN).copied().collect()
    }

    fn talkgroups(&mut self) -> Vec<TalkgroupRecord> {
        let all = &self.codeplug.talkgroups;
        let dropped = all
            .iter()
            .skip(MAX_TALKGROUPS)
            .map(|t| t.name.as_str())
            .collect();
        self.over_limit(ItemKind::Talkgroup, dropped, MAX_TALKGROUPS);
        let mut records = Vec::new();
        for (i, tg) in all.iter().take(MAX_TALKGROUPS).enumerate() {
            // Talkgroup texts are stored with 7 bits per character.
            let name = self.name(ItemKind::Talkgroup, &tg.id, &tg.name, i, true);
            let mut strings = vec![name];
            for n in 2..=TALKGROUP_STRINGS {
                let text = self
                    .kept(&tg.extras, &format!("text {n}"))
                    .map_or("", String::as_str);
                strings.push(text.bytes().filter(|b| (0x20..0x7f).contains(b)).collect());
            }
            let modeled = talkgroup_flags(tg.call_type, tg.alert);
            // Kept flags carry unknown bits; they are used while the call type and alert match.
            let flags = self
                .kept(&tg.extras, KEY_FLAGS)
                .and_then(|f| u8::from_str_radix(f, 16).ok())
                .filter(|f| f & (FLAG_TYPE_MASK | FLAG_ALERT) == modeled)
                .unwrap_or(modeled);
            records.push(TalkgroupRecord {
                number: tg.number.value(),
                flags,
                strings,
            });
        }
        records
    }

    fn radio_ids(&mut self) -> Vec<RadioIdRecord> {
        let all = &self.codeplug.radio_ids;
        let dropped = all
            .iter()
            .skip(MAX_RADIO_IDS)
            .map(|r| r.name.as_str())
            .collect();
        self.over_limit(ItemKind::RadioId, dropped, MAX_RADIO_IDS);
        let mut records = Vec::new();
        for (i, r) in all.iter().take(MAX_RADIO_IDS).enumerate() {
            let name = self.name(ItemKind::RadioId, &r.id, &r.name, i, false);
            records.push(RadioIdRecord {
                number: r.number.value(),
                name,
            });
        }
        records
    }

    fn rx_groups(&mut self, talkgroups: &HashMap<&Id, usize>) -> Vec<RxGroupRecord> {
        let all = &self.codeplug.talkgroup_lists;
        let dropped = all
            .iter()
            .skip(MAX_RX_GROUPS)
            .map(|l| l.name.as_str())
            .collect();
        self.over_limit(ItemKind::TalkgroupList, dropped, MAX_RX_GROUPS);
        let mut records = Vec::new();
        for (i, list) in all.iter().take(MAX_RX_GROUPS).enumerate() {
            let name = self.name(ItemKind::TalkgroupList, &list.id, &list.name, i, false);
            let members = self.members(
                ItemKind::TalkgroupList,
                (&list.id, &list.name),
                &list.talkgroups,
                talkgroups,
                MAX_TALKGROUPS_PER_RX_GROUP,
            );
            records.push(RxGroupRecord {
                name,
                members: members
                    .into_iter()
                    .filter_map(|m| u16::try_from(m).ok())
                    .collect(),
            });
        }
        records
    }

    /// The positions of a list's members that are written, reporting the others.
    fn members(
        &mut self,
        kind: ItemKind,
        (id, name): (&Id, &str),
        members: &[Id],
        written: &HashMap<&Id, usize>,
        max: usize,
    ) -> Vec<usize> {
        let member_kind = if kind == ItemKind::TalkgroupList {
            ItemKind::Talkgroup
        } else {
            ItemKind::Channel
        };
        let names = self.codeplug.names();
        let display = |m: &Id| names.name(member_kind, m).unwrap_or(m.as_str()).to_string();
        let mut found = Vec::new();
        let mut missing = Vec::new();
        let mut overflow = Vec::new();
        for m in members {
            match written.get(m) {
                None => missing.push(display(m)),
                Some(_) if found.len() >= max => overflow.push(display(m)),
                Some(&p) => found.push(p),
            }
        }
        let member_noun = member_kind.noun();
        let noun = kind.noun();
        for (problem, left_out) in [
            ("they are not in the output", missing),
            ("the list is full", overflow),
        ] {
            if left_out.is_empty() {
                continue;
            }
            let shown: Vec<&str> = left_out.iter().map(String::as_str).collect();
            self.diags.push(
                Diagnostic::new(
                    Code::ReferenceDropped,
                    format!(
                        "{} {member_noun}(s) were removed from the {noun} \"{name}\" because {problem} (at most {max}): {}",
                        left_out.len(),
                        list_some(&shown)
                    ),
                )
                .item(kind, id.as_str(), name),
            );
        }
        found
    }

    /// The channel records and each written channel's slot number.
    fn channels(&mut self, refs: &Refs) -> (Vec<ChannelRecord>, HashMap<Id, u16>) {
        let defaults = [
            default_record(self.model, false),
            default_record(self.model, true),
        ];
        let mut writable: Vec<&Channel> = Vec::new();
        for channel in &self.codeplug.channels {
            let problem = if matches!(channel.mode, Mode::Am(_)) {
                Some("it is an AM channel, and the radio only has FM and DMR channels".to_string())
            } else {
                frequency_problem(channel)
            };
            match problem {
                Some(problem) => self.diags.push(
                    Diagnostic::new(
                        Code::ItemDropped,
                        format!("Channel \"{}\" was left out: {problem}", channel.name),
                    )
                    .item(ItemKind::Channel, channel.id.as_str(), &channel.name)
                    .help("Check the channel in the source codeplug."),
                ),
                None => writable.push(channel),
            }
        }
        let dropped = writable
            .iter()
            .skip(MAX_CHANNELS)
            .map(|c| c.name.as_str())
            .collect();
        self.over_limit(ItemKind::Channel, dropped, MAX_CHANNELS);
        writable.truncate(MAX_CHANNELS);

        let mut records = Vec::new();
        let mut slots = HashMap::new();
        let mut defaulted_power: Vec<&str> = Vec::new();
        let mut next: u16 = 0;
        for (i, channel) in writable.iter().enumerate() {
            // A kept slot number (a gap in the CPS's numbering) is used while it leaves room for
            // the channels after it.
            let room = u16::try_from(writable.len() - i).unwrap_or(u16::MAX);
            let slot = self
                .kept(&channel.extras, KEY_SLOT)
                .and_then(|s| s.parse::<u16>().ok())
                .filter(|&s| s >= next && s <= FIRST_VFO_SLOT.saturating_sub(room))
                .unwrap_or(next);
            next = slot + 1;
            let digital = matches!(channel.mode, Mode::Dmr(_));
            let size = CHANNEL_FIXED + self.model.layout.channel_tail;
            let base = self
                .kept(&channel.extras, KEY_RECORD)
                .and_then(|r| unhex(r))
                .filter(|r| r.len() == size)
                .or_else(|| defaults.get(usize::from(digital)).cloned().flatten())
                .filter(|r| r.len() == size)
                .unwrap_or_else(|| vec![0; size]);
            let (fixed, tail) = base.split_at(CHANNEL_FIXED);
            let mut fixed = fixed.to_vec();
            if channel.power == Power::Default {
                defaulted_power.push(&channel.name);
            }
            self.channel_fields(channel, slot, &mut fixed, refs);
            let name = self.name(ItemKind::Channel, &channel.id, &channel.name, i, false);
            slots.insert(channel.id.clone(), slot);
            records.push(ChannelRecord {
                fixed,
                name,
                tail: tail.to_vec(),
            });
        }
        if !defaulted_power.is_empty() {
            self.diags.push(
                Diagnostic::new(
                    Code::DefaultApplied,
                    format!(
                        "{} channel(s) leave the power to the radio; the radio needs a level, so the lowest (Low) was written: {}",
                        defaulted_power.len(),
                        list_some(&defaulted_power)
                    ),
                )
                .help("Choose the power level in the CPS if Low is not wanted."),
            );
        }
        // Levels read from this driver's own file go back unchanged; others were mapped.
        let from_elsewhere = self.codeplug.source.as_deref() != Some(self.model.info.id);
        if let Some(note) = self.model.power_note
            && from_elsewhere
            && !records.is_empty()
        {
            self.diags.push(
                Diagnostic::new(Code::ValueChanged, note.to_string())
                    .field("power")
                    .help("Check the power level of each channel in the CPS before transmitting."),
            );
        }
        self.report_not_written(&writable);
        (records, slots)
    }

    fn report_not_written(&mut self, channels: &[&Channel]) {
        let count = |f: &dyn Fn(&Channel) -> bool| channels.iter().filter(|c| f(c)).count();
        let notes = [
            (
                count(&|c| matches!(c.tx_timeout, Timeout::Seconds(_))),
                "per-channel transmit timeout (the radio has one global timer)",
            ),
            (
                count(
                    &|c| matches!(&c.mode, Mode::Fm(f) if matches!(f.squelch, Squelch::Percent(_))),
                ),
                "per-channel squelch level (the radio has one global setting)",
            ),
            (
                count(&|c| c.scan.skip_zone || c.scan.skip_all),
                "scan skip flags (build scan lists with only the channels to scan)",
            ),
        ];
        for (n, what) in notes {
            if n > 0 {
                self.diags.push(Diagnostic::new(
                    Code::DataNotWritten,
                    format!(
                        "The Anytone codeplug has no {what}; it was not written for {n} channel(s)"
                    ),
                ));
            }
        }
    }

    /// A "value changed" warning located at a channel.
    fn changed(&mut self, channel: &Channel, field: &str, message: String, change: (&str, &str)) {
        self.diags.push(
            Diagnostic::new(Code::ValueChanged, message)
                .item(ItemKind::Channel, channel.id.as_str(), &channel.name)
                .field(field)
                .change(change.0, change.1),
        );
    }

    fn reference_dropped(&mut self, channel: &Channel, kind: ItemKind, id: &Id, used: &str) {
        let names = self.codeplug.names();
        let target = names.name(kind, id).unwrap_or(id.as_str()).to_string();
        self.diags.push(
            Diagnostic::new(
                Code::ReferenceDropped,
                format!(
                    "Channel \"{}\" no longer uses the {} \"{target}\" because it is not in the output; {used} is used",
                    channel.name,
                    kind.noun()
                ),
            )
            .item(ItemKind::Channel, channel.id.as_str(), &channel.name)
            .change(target, used),
        );
    }

    /// Sets the modeled fields of a channel record (see `read::modeled_positions`).
    fn channel_fields(&mut self, channel: &Channel, slot: u16, f: &mut [u8], refs: &Refs) {
        let digital = matches!(channel.mode, Mode::Dmr(_));
        put_u16(f, 0, slot);
        let rx = self.ten_hz(channel, "rx_frequency", channel.rx_frequency);
        let tx = if channel.rx_only && !in_range(channel.tx_frequency) {
            // A receive-only channel's TX frequency is never used; other formats may leave it 0.
            self.changed(
                channel,
                "tx_frequency",
                "This receive-only channel has no usable transmit frequency; the receive frequency is written instead".to_string(),
                (&channel.tx_frequency.to_string(), &channel.rx_frequency.to_string()),
            );
            rx
        } else {
            self.ten_hz(channel, "tx_frequency", channel.tx_frequency)
        };
        put_u32(f, at::RX, rx);
        let (direction, offset) = match tx.cmp(&rx) {
            std::cmp::Ordering::Equal if self.model.layout.simplex_offset_is_rx => (0, rx),
            std::cmp::Ordering::Equal => (0, 0),
            std::cmp::Ordering::Greater => (1, tx - rx),
            std::cmp::Ordering::Less => (2, rx - tx),
        };
        put(f, at::DIRECTION, direction);
        put_u32(f, at::OFFSET, offset);

        // A mixed-mode channel keeps its type while its transmit mode is unchanged.
        let kept_type = match byte(f, at::TYPE) {
            2 => Some(ChannelType::MixedTxAnalog),
            3 => Some(ChannelType::MixedTxDigital),
            _ => None,
        }
        .filter(|t| t.tx_digital() == digital);
        let plain = if digital {
            ChannelType::Digital
        } else {
            ChannelType::Analog
        };
        put(f, at::TYPE, channel_type_byte(kept_type.unwrap_or(plain)));
        put(f, at::POWER, self.power(channel));
        put(f, at::PTT_PROHIBIT, u8::from(channel.rx_only));
        put(f, at::PERMIT, self.permit(channel, digital));

        let scan = match &channel.scan.scan_list {
            None => NO_SCAN_LIST,
            Some(id) => match refs.scan_lists.get(id).and_then(|&p| u8::try_from(p).ok()) {
                Some(p) => p,
                None => {
                    self.reference_dropped(channel, ItemKind::ScanList, id, "none");
                    NO_SCAN_LIST
                }
            },
        };
        put(f, at::SCAN_LIST, scan);

        match &channel.mode {
            Mode::Fm(fm) => self.fm_fields(channel, fm, f),
            Mode::Dmr(dmr) => self.dmr_fields(channel, dmr, f, refs),
            Mode::Am(_) => {}
        }
    }

    /// A frequency in the file's 10 Hz units, rounding (reported) if needed.
    fn ten_hz(&mut self, channel: &Channel, field: &str, frequency: Frequency) -> u32 {
        let units = frequency.hz().saturating_add(5) / 10;
        let used = Frequency::from_hz(units * 10);
        if used != frequency {
            self.changed(
                channel,
                field,
                format!("{frequency} has more precision than the file holds (10 Hz steps); it was rounded"),
                (&frequency.to_string(), &used.to_string()),
            );
        }
        u32::try_from(units).unwrap_or(0)
    }

    fn power(&mut self, channel: &Channel) -> u8 {
        let Power::Milliwatts(requested) = channel.power else {
            return 0; // reported once for all channels
        };
        // The highest level that does not exceed the request (REQUIREMENTS R-CONV-03).
        let best = POWER_LEVELS.iter().rposition(|(_, mw)| *mw <= requested);
        let index = best.unwrap_or(0);
        let (name, level) = POWER_LEVELS.get(index).copied().unwrap_or(("Low", 1000));
        if level != requested {
            let used = format!("{name} ({})", Power::Milliwatts(level));
            let message = if best.is_none() {
                format!(
                    "Power {} is below the lowest Anytone level; {used} is used, which is more than requested",
                    Power::Milliwatts(requested)
                )
            } else {
                format!(
                    "Power {} is not an Anytone level; {used}, the highest level that does not exceed it, is used",
                    Power::Milliwatts(requested)
                )
            };
            self.changed(
                channel,
                "power",
                message,
                (&Power::Milliwatts(requested).to_string(), &used),
            );
        }
        u8::try_from(index).unwrap_or(0)
    }

    fn permit(&mut self, channel: &Channel, digital: bool) -> u8 {
        let (_, used) = vocab::permit_cell(digital, channel.tx_permit);
        if used != channel.tx_permit {
            self.changed(
                channel,
                "tx_permit",
                format!(
                    "The radio has no \"{}\" setting for {} channels; \"channel free\" is used, which only transmits when the channel is clear",
                    permit_words(channel.tx_permit),
                    if digital { "digital" } else { "analog" },
                ),
                (permit_words(channel.tx_permit), permit_words(used)),
            );
        }
        match (digital, used) {
            (false, TxPermit::DifferentTone) | (true, TxPermit::ChannelFree) => 1,
            (false, TxPermit::ChannelFree) | (true, TxPermit::DifferentColorCode) => 2,
            (true, TxPermit::SameColorCode) => 3,
            _ => 0,
        }
    }

    fn fm_fields(&mut self, channel: &Channel, fm: &FmSettings, f: &mut [u8]) {
        let wide = fm.bandwidth >= FmSettings::WIDE;
        let bandwidth = if wide {
            FmSettings::WIDE
        } else {
            FmSettings::NARROW
        };
        if fm.bandwidth != bandwidth {
            self.changed(
                channel,
                "bandwidth",
                format!("The radio only has 12.5 and 25 kHz channels; {bandwidth} is used"),
                (&fm.bandwidth.to_string(), &bandwidth.to_string()),
            );
        }
        put(f, at::BANDWIDTH, u8::from(wide));

        let mut rx = self.usable_tone(channel, "rx_tone", fm.rx_tone);
        let tx = self.usable_tone(channel, "tx_tone", fm.tx_tone);
        // One custom CTCSS value per channel, shared by receive and transmit.
        let custom = |tone: Option<Tone>| match tone {
            Some(Tone::Ctcss(t)) if !vocab::in_tone_list(t) => Some(t),
            _ => None,
        };
        if let (Some(r), Some(t)) = (custom(rx), custom(tx))
            && r != t
        {
            self.changed(
                channel,
                "rx_tone",
                format!("The radio holds only one custom CTCSS tone per channel; the receive tone {} Hz was dropped and the transmit tone {} Hz kept", r.format_hz(), t.format_hz()),
                (&vocab::tone_text(rx), "Off"),
            );
            rx = None;
        }
        if let Some(c) = custom(tx).or(custom(rx)) {
            put_u16(f, at::CUSTOM_CTCSS, c.decihertz());
        }
        // Without a receive tone the decode and squelch bytes stay as kept (the CPS may hold a
        // decode tone that carrier squelch ignores).
        if rx.is_some() {
            put_tone(f, at::DECODE, rx);
            put(f, at::SQUELCH, 1);
        }
        put_tone(f, at::ENCODE, tx);
    }

    fn usable_tone(&mut self, channel: &Channel, field: &str, tone: Option<Tone>) -> Option<Tone> {
        if let Some(Tone::Ctcss(t)) = tone
            && !vocab::tone_is_writable(t)
        {
            self.changed(
                channel,
                field,
                format!("The CTCSS tone {t} is outside what the radio can hold (62.5-254.1 Hz and custom tones from 50 to 260 Hz); no tone is used"),
                (&t.to_string(), "Off"),
            );
            return None;
        }
        tone
    }

    fn dmr_fields(&mut self, channel: &Channel, dmr: &DmrSettings, f: &mut [u8], refs: &Refs) {
        put(f, at::COLOR_CODE, dmr.color_code.value());
        put(f, at::TIMESLOT, u8::from(dmr.timeslot).saturating_sub(1));

        let list = dmr
            .talkgroup_list
            .as_ref()
            .map(|id| (id, refs.rx_groups.get(id)));
        let list_byte = match list {
            None => 0,
            Some((_, Some(&p))) => u8::try_from(p + 1).unwrap_or(0),
            Some((id, None)) => {
                self.reference_dropped(channel, ItemKind::TalkgroupList, id, "none");
                0
            }
        };
        put(f, at::RX_GROUP, list_byte);

        // The record always names a contact: the channel's own, else the first of its RX group
        // list, else the first contact.
        let own = dmr
            .talkgroup
            .as_ref()
            .and_then(|id| refs.talkgroups.get(id).copied());
        if let Some(id) = &dmr.talkgroup
            && own.is_none()
        {
            self.reference_dropped(channel, ItemKind::Talkgroup, id, "another contact");
        }
        let contact = own.or_else(|| {
            let group = refs.rx_group_members.get(usize::from(list_byte).checked_sub(1)?)?;
            let first = usize::from(*group.members.first()?);
            let name = self.codeplug.talkgroups.get(first).map_or("", |t| t.name.as_str());
            self.changed(
                channel,
                "talkgroup",
                format!("Channel \"{}\" has no transmit contact; the radio needs one, so the first contact of its receive group list, \"{name}\", was written", channel.name),
                ("none", name),
            );
            Some(first)
        });
        let contact = contact.unwrap_or_else(|| {
            if let Some(first) = self.codeplug.talkgroups.first() {
                let name = first.name.clone();
                self.changed(
                    channel,
                    "talkgroup",
                    format!("Channel \"{}\" has no transmit contact; the radio needs one, so the first contact, \"{name}\", was written", channel.name),
                    ("none", &name),
                );
            }
            0
        });
        put_u16(f, at::CONTACT, u16::try_from(contact).unwrap_or(0));

        let radio = dmr
            .radio_id
            .as_ref()
            .and_then(|id| refs.radio_ids.get(id).copied());
        if let Some(id) = &dmr.radio_id
            && radio.is_none()
        {
            self.reference_dropped(channel, ItemKind::RadioId, id, "the first radio ID");
        }
        put_u16(
            f,
            at::RADIO_ID,
            u16::try_from(radio.unwrap_or(0)).unwrap_or(0),
        );
    }

    fn zones(&mut self, slots: &HashMap<Id, u16>) -> Vec<ZoneRecord> {
        let all = &self.codeplug.zones;
        let dropped = all
            .iter()
            .skip(MAX_ZONES)
            .map(|z| z.name.as_str())
            .collect();
        self.over_limit(ItemKind::Zone, dropped, MAX_ZONES);
        let channel_index: HashMap<&Id, usize> =
            slots.iter().map(|(id, &s)| (id, usize::from(s))).collect();
        let mut records = Vec::new();
        for (i, zone) in all.iter().take(MAX_ZONES).enumerate() {
            let name = self.name(ItemKind::Zone, &zone.id, &zone.name, i, false);
            let members: Vec<u16> = self
                .members(
                    ItemKind::Zone,
                    (&zone.id, &zone.name),
                    &zone.channels,
                    &channel_index,
                    MAX_CHANNELS_PER_ZONE,
                )
                .into_iter()
                .filter_map(|s| u16::try_from(s).ok())
                .collect();
            // The channel shown on side A or B: kept by channel id or as "slot N", else the
            // first member.
            let side = |key: &str| {
                let kept = self.kept(&zone.extras, key)?;
                match kept.strip_prefix("slot ") {
                    Some(n) => n.parse().ok(),
                    None => slots.get(&Id::new(kept.as_str())).copied(),
                }
            };
            let first = members.first().copied().unwrap_or(0);
            records.push(ZoneRecord {
                a: side(KEY_ZONE_A).unwrap_or(first),
                b: side(KEY_ZONE_B).unwrap_or(first),
                hide: self
                    .kept(&zone.extras, KEY_HIDE)
                    .and_then(|h| h.parse().ok())
                    .unwrap_or(0),
                members,
                name,
            });
        }
        records
    }

    fn scan_lists(
        &mut self,
        slots: &HashMap<Id, u16>,
        zones: &[ZoneRecord],
        template: &RdtFile,
    ) -> Vec<ScanListRecord> {
        let all = &self.codeplug.scan_lists;
        let dropped = all
            .iter()
            .skip(MAX_SCAN_LISTS)
            .map(|l| l.name.as_str())
            .collect();
        self.over_limit(ItemKind::ScanList, dropped, MAX_SCAN_LISTS);
        let size = self.model.layout.scan_settings;
        let default_settings = template_scan_settings(self.model)
            .or_else(|| template.scan_lists.first().map(|s| s.settings.clone()))
            .filter(|s| s.len() == size)
            .unwrap_or_else(|| vec![0; size]);
        let channel_index: HashMap<&Id, usize> =
            slots.iter().map(|(id, &s)| (id, usize::from(s))).collect();
        let mut records = Vec::new();
        for (i, list) in all.iter().take(MAX_SCAN_LISTS).enumerate() {
            let name = self.name(ItemKind::ScanList, &list.id, &list.name, i, false);
            let settings = self
                .kept(&list.extras, KEY_SCAN_SETTINGS)
                .and_then(|s| unhex(s))
                .filter(|s| s.len() == size)
                .unwrap_or_else(|| default_settings.clone());
            let members = self
                .members(
                    ItemKind::ScanList,
                    (&list.id, &list.name),
                    &list.channels,
                    &channel_index,
                    MAX_CHANNELS_PER_SCAN_LIST,
                )
                .into_iter()
                .filter_map(|s| u16::try_from(s).ok())
                .map(|slot| ScanMember {
                    flag: if self.model.layout.scan_flag_is_zone {
                        first_zone(zones, slot)
                    } else {
                        0
                    },
                    slot,
                })
                .collect();
            records.push(ScanListRecord {
                name,
                settings,
                members,
            });
        }
        records
    }
}

/// The position of the first zone holding the channel in `slot` (0 if none).
fn first_zone(zones: &[ZoneRecord], slot: u16) -> u8 {
    zones
        .iter()
        .position(|z| z.members.contains(&slot))
        .and_then(|p| u8::try_from(p).ok())
        .unwrap_or(0)
}

fn in_range(frequency: Frequency) -> bool {
    FREQUENCY_RANGES
        .iter()
        .any(|(low, high)| frequency >= *low && frequency <= *high)
}

/// What is wrong with a channel's frequencies, if anything (a receive-only channel's TX
/// frequency is not used).
fn frequency_problem(channel: &Channel) -> Option<String> {
    let ranges: Vec<String> = FREQUENCY_RANGES
        .iter()
        .map(|(low, high)| format!("{}-{}", low.format_mhz(0), high))
        .collect();
    let outside = |what: &str, f: Frequency| {
        format!(
            "its {what} frequency {f} is outside the {} the radios can use",
            ranges.join(" and ")
        )
    };
    if !in_range(channel.rx_frequency) {
        return Some(outside("receive", channel.rx_frequency));
    }
    if !channel.rx_only && !in_range(channel.tx_frequency) {
        return Some(outside("transmit", channel.tx_frequency));
    }
    None
}

fn put(bytes: &mut [u8], at: usize, value: u8) {
    if let Some(b) = bytes.get_mut(at) {
        *b = value;
    }
}

fn put_u16(bytes: &mut [u8], at: usize, value: u16) {
    for (i, b) in value.to_le_bytes().into_iter().enumerate() {
        put(bytes, at + i, b);
    }
}

fn put_u32(bytes: &mut [u8], at: usize, value: u32) {
    for (i, b) in value.to_le_bytes().into_iter().enumerate() {
        put(bytes, at + i, b);
    }
}

/// A tone's type byte and its CTCSS index or DCS value. The bytes of the unused kind keep what
/// they had (the CPS leaves them too).
fn put_tone(f: &mut [u8], base: usize, tone: Option<Tone>) {
    match tone {
        None => put(f, base, TONE_OFF),
        Some(Tone::Ctcss(t)) => {
            put(f, base, TONE_CTCSS);
            let index = ctcss_list().position(|dhz| dhz == t.decihertz());
            let index = index
                .and_then(|i| u8::try_from(i).ok())
                .unwrap_or(CUSTOM_INDEX);
            put(f, base + 1, index);
        }
        Some(Tone::Dcs(c)) => {
            put(f, base, TONE_DCS);
            let code = u16::from_str_radix(&c.octal(), 8).unwrap_or(0);
            let inverted = c.polarity() == crate::values::DcsPolarity::Inverted;
            put_u16(
                f,
                base + 2,
                if inverted { code | DCS_INVERTED } else { code },
            );
        }
    }
}

/// A TX permit setting in words a radio operator would use.
fn permit_words(permit: TxPermit) -> &'static str {
    match permit {
        TxPermit::Always => "always",
        TxPermit::ChannelFree => "channel free",
        TxPermit::DifferentTone => "different tone",
        TxPermit::SameColorCode => "same color code",
        TxPermit::DifferentColorCode => "different color code",
    }
}

/// "A", "B", "C" and 12 more, for messages that name many items.
fn list_some(names: &[&str]) -> String {
    const MAX_LISTED: usize = 8;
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
