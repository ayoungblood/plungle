//! Reading an `.rdt` file into the shared model.
//!
//! References in the file are positions (talkgroups, lists, radio IDs) or channel slot numbers
//! (zone and scan list members), so they resolve exactly; only values the model cannot hold
//! produce diagnostics. Whatever is not modeled stays in extras (see [`super`]'s `KEY_*`), so
//! writing the codeplug back with the same driver reproduces the file.

use std::collections::{BTreeMap, HashMap};

use super::layout::{self, ChannelRecord, FIRST_VFO_SLOT, LayoutError, RdtFile};
use super::{
    KEY_FILE_NAME, KEY_FLAGS, KEY_HIDE, KEY_MID, KEY_RECORD, KEY_REST, KEY_SCAN_SETTINGS,
    KEY_SECTION_A, KEY_SETTINGS, KEY_SLOT, KEY_TALKGROUP_END, KEY_VFO, KEY_ZONE_A, KEY_ZONE_B,
    Model, hex,
};
use crate::diagnostics::{Code, Diagnostic, Diagnostics, Fatal, ItemKind};
use crate::drivers::anytone::vocab::ChannelType;
use crate::model::{
    CallType, Channel, ChannelScan, Codeplug, DmrSettings, Extras, FmSettings, Id, IdAllocator,
    Mode, Provenance, RadioId, ScanList, Talkgroup, TalkgroupList, TxPermit, Zone,
};
use crate::package::File;
use crate::values::{
    ColorCode, CtcssTone, DcsCode, DcsPolarity, DmrNumber, Frequency, Power, Squelch, Timeout,
    Timeslot, Tone,
};

/// Byte offsets in a channel record's fixed part (docs/radios/anytone_rdt.md, "Channels").
pub(super) mod at {
    pub const RX: usize = 2; // u32, 10 Hz
    pub const DIRECTION: usize = 6; // 0 none, 1 plus, 2 minus
    pub const OFFSET: usize = 7; // u32, 10 Hz
    pub const TYPE: usize = 11;
    pub const POWER: usize = 12;
    pub const BANDWIDTH: usize = 13;
    pub const PTT_PROHIBIT: usize = 15;
    pub const DECODE: usize = 18; // type, CTCSS index, u16 DCS
    pub const ENCODE: usize = 22; // same
    pub const CUSTOM_CTCSS: usize = 26; // u16, 0.1 Hz
    pub const CONTACT: usize = 28; // u16 talkgroup position
    pub const RADIO_ID: usize = 30; // u16 radio ID position
    pub const PERMIT: usize = 32;
    pub const SQUELCH: usize = 33; // 0 carrier, 1 CTCSS/DCS
    pub const SCAN_LIST: usize = 34; // position, 0xff none
    pub const RX_GROUP: usize = 35; // position + 1, 0 none
    pub const COLOR_CODE: usize = 40;
    pub const TIMESLOT: usize = 41; // 0 = slot 1
}

/// Tone type bytes.
pub(super) const TONE_OFF: u8 = 0;
pub(super) const TONE_CTCSS: u8 = 1;
pub(super) const TONE_DCS: u8 = 2;
/// The CTCSS index that means "the channel's custom tone".
pub(super) const CUSTOM_INDEX: u8 = 51;
/// The DCS value bit for inverted polarity.
pub(super) const DCS_INVERTED: u16 = 0x200;
pub(super) const NO_SCAN_LIST: u8 = 0xff;

/// Talkgroup flag bits: call type (`0x10` group, `0x20` all call, `0` private) and call alert.
pub(super) const FLAG_TYPE_MASK: u8 = 0x30;
pub(super) const FLAG_GROUP: u8 = 0x10;
pub(super) const FLAG_ALL_CALL: u8 = 0x20;
pub(super) const FLAG_ALERT: u8 = 0x80;

/// The flags byte for a call type and alert setting.
pub(super) fn talkgroup_flags(call_type: CallType, alert: bool) -> u8 {
    let kind = match call_type {
        CallType::Group => FLAG_GROUP,
        CallType::AllCall => FLAG_ALL_CALL,
        CallType::Private => 0,
    };
    if alert { kind | FLAG_ALERT } else { kind }
}

/// Power level names, lowest first, with the D878UV's wattages (as the CSV driver).
pub(super) const POWER_LEVELS: [(&str, u32); 4] = [
    ("Low", 1000),
    ("Mid", 2500),
    ("High", 5000),
    ("Turbo", 7000),
];

/// The CPS's CTCSS list: 62.5 Hz, then the 50 standard tones (index 0 to 50).
pub(super) fn ctcss_list() -> impl Iterator<Item = u16> {
    std::iter::once(625).chain(CtcssTone::STANDARD)
}

pub(super) fn byte(bytes: &[u8], at: usize) -> u8 {
    bytes.get(at).copied().unwrap_or(0)
}

pub(super) fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([byte(bytes, at), byte(bytes, at + 1)])
}

pub(super) fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([
        byte(bytes, at),
        byte(bytes, at + 1),
        byte(bytes, at + 2),
        byte(bytes, at + 3),
    ])
}

/// Names are stored in the Windows code page the CPS runs with; Windows-1252 for Western names.
pub(super) fn name_text(bytes: &[u8]) -> String {
    let (text, _) = encoding_rs::WINDOWS_1252.decode_without_bom_handling(bytes);
    text.into_owned()
}

/// The channel type byte (2 and 3 are inferred: no file has them).
fn channel_type(value: u8) -> Option<ChannelType> {
    match value {
        0 => Some(ChannelType::Analog),
        1 => Some(ChannelType::Digital),
        2 => Some(ChannelType::MixedTxAnalog),
        3 => Some(ChannelType::MixedTxDigital),
        _ => None,
    }
}

pub(super) fn channel_type_byte(t: ChannelType) -> u8 {
    match t {
        ChannelType::Analog => 0,
        ChannelType::Digital => 1,
        ChannelType::MixedTxAnalog => 2,
        ChannelType::MixedTxDigital => 3,
    }
}

/// A tone from its type byte, CTCSS index, DCS value and the channel's custom CTCSS value.
fn tone(kind: u8, index: u8, dcs: u16, custom: u16) -> Result<Option<Tone>, String> {
    match kind {
        TONE_OFF => Ok(None),
        TONE_CTCSS if index == CUSTOM_INDEX => CtcssTone::from_decihertz(custom)
            .map(|t| Some(Tone::Ctcss(t)))
            .map_err(|e| e.0),
        TONE_CTCSS => ctcss_list()
            .nth(usize::from(index))
            .and_then(|dhz| CtcssTone::from_decihertz(dhz).ok())
            .map(|t| Some(Tone::Ctcss(t)))
            .ok_or_else(|| format!("CTCSS tone number {index} is not in the CPS's list")),
        TONE_DCS => {
            let polarity = if dcs & DCS_INVERTED != 0 {
                DcsPolarity::Inverted
            } else {
                DcsPolarity::Normal
            };
            DcsCode::new(&format!("{:o}", dcs & 0x1ff), polarity)
                .map(|c| Some(Tone::Dcs(c)))
                .map_err(|e| e.0)
        }
        other => Err(format!("tone type {other} is not off, CTCSS or DCS")),
    }
}

/// The byte positions of a tone that are in use (type, and the index or DCS value), plus the
/// custom CTCSS value if the tone uses it.
fn tone_positions(base: usize, record: &[u8]) -> Vec<usize> {
    let mut used = vec![base];
    match byte(record, base) {
        TONE_CTCSS => {
            used.push(base + 1);
            if byte(record, base + 1) == CUSTOM_INDEX {
                used.extend([at::CUSTOM_CTCSS, at::CUSTOM_CTCSS + 1]);
            }
        }
        TONE_DCS => used.extend([base + 2, base + 3]),
        _ => {}
    }
    used
}

/// What a channel record says about its tones' use, which decides which bytes are modeled.
pub(super) struct ToneUse {
    /// The decode tone is used (squelch mode CTCSS/DCS and a tone set).
    pub decode: bool,
    /// The squelch byte follows from the decode tone (so it is modeled).
    pub squelch: bool,
}

pub(super) fn tone_use(record: &[u8]) -> ToneUse {
    let squelch = byte(record, at::SQUELCH);
    let decode_kind = byte(record, at::DECODE);
    ToneUse {
        decode: squelch == 1 && decode_kind != TONE_OFF,
        // Carrier with a decode tone, or CTCSS/DCS without one, cannot be rebuilt from the
        // model: the squelch byte is then kept as it is.
        squelch: (squelch == 1) == (decode_kind != TONE_OFF) || squelch == 0,
    }
}

/// The positions in a channel's fixed part that the model holds, for a record of this mode.
/// Everything else is kept from the source (or the template) when writing.
pub(super) fn modeled_positions(record: &[u8], digital: bool, mixed: bool) -> Vec<usize> {
    let mut positions: Vec<usize> = vec![0, 1]; // slot
    positions.extend(at::RX..at::RX + 4);
    positions.push(at::DIRECTION);
    positions.extend(at::OFFSET..at::OFFSET + 4);
    if !mixed {
        positions.push(at::TYPE);
    }
    positions.extend([at::POWER, at::PTT_PROHIBIT, at::PERMIT, at::SCAN_LIST]);
    if digital {
        positions.extend([at::CONTACT, at::CONTACT + 1, at::RADIO_ID, at::RADIO_ID + 1]);
        positions.extend([at::RX_GROUP, at::COLOR_CODE, at::TIMESLOT]);
    } else {
        positions.push(at::BANDWIDTH);
        let usage = tone_use(record);
        if usage.decode {
            positions.extend(tone_positions(at::DECODE, record));
        }
        if usage.squelch {
            positions.push(at::SQUELCH);
        }
        positions.extend(tone_positions(at::ENCODE, record));
    }
    positions
}

/// The record bytes (fixed part and tail) with the modeled positions set to 0.
pub(super) fn masked(fixed: &[u8], tail: &[u8], positions: &[usize]) -> Vec<u8> {
    let mut bytes: Vec<u8> = fixed.iter().chain(tail).copied().collect();
    for &p in positions {
        if let Some(b) = bytes.get_mut(p) {
            *b = 0;
        }
    }
    bytes
}

/// The record a new channel of this mode starts from: the template's first channel of that
/// mode, with its modeled bytes cleared. `None` if the template has none.
pub(super) fn default_record(model: &Model, digital: bool) -> Option<Vec<u8>> {
    let file = layout::parse(model.template, &model.layout).ok()?;
    file.channels
        .iter()
        .filter(|c| c.slot() < FIRST_VFO_SLOT)
        .find(|c| (byte(&c.fixed, at::TYPE) == 1) == digital && byte(&c.fixed, at::TYPE) <= 1)
        .map(|c| {
            let positions = modeled_positions(&c.fixed, digital, false);
            masked(&c.fixed, &c.tail, &positions)
        })
}

// --- the whole file -------------------------------------------------------------------------------

pub(super) fn read_file(
    model: &Model,
    file: &File,
    diags: &mut Diagnostics,
) -> Result<Codeplug, Fatal> {
    let rdt = layout::parse(&file.bytes, &model.layout).map_err(|e| {
        let problem = match e {
            LayoutError::TooShort => "is too short to be a codeplug",
            LayoutError::NoTrailer => "does not end with its revision string, so it is cut short or damaged",
            LayoutError::NotFound => "has a layout plungle does not recognize (its channels could not be found)",
        };
        Fatal::from(
            Diagnostic::new(Code::WrongFormat, format!("\"{}\" {problem}", file.path))
                .file(file.path.clone())
                .help("Save the codeplug again in the CPS and try that file. If it still fails, please report it with the file: the layout was worked out from a few sample files only."),
        )
    })?;
    let expected = file.bytes.len().saturating_sub(14);
    if layout::stored_length(&file.bytes).map(|n| n as usize) != Some(expected) {
        diags.push(
            Diagnostic::new(
                Code::InvalidValue,
                format!(
                    "\"{}\" records a different length than it has; it may be damaged",
                    file.path
                ),
            )
            .file(file.path.clone())
            .help("Open it in the CPS to check it, and save it again."),
        );
    }

    let mut reader = Reader {
        model,
        file: &file.path,
        diags,
    };
    let mut codeplug = Codeplug {
        source: Some(model.info.id.to_string()),
        ..Codeplug::default()
    };
    codeplug.radio_ids = reader.radio_ids(&rdt);
    codeplug.talkgroups = reader.talkgroups(&rdt);
    codeplug.talkgroup_lists = reader.rx_groups(&rdt, &codeplug.talkgroups);
    let (channels, slots, vfos) = reader.channels(&rdt, &codeplug);
    codeplug.channels = channels;
    codeplug.scan_lists = reader.scan_lists(&rdt, &slots);
    codeplug.zones = reader.zones(&rdt, &slots);
    // Channels refer to scan lists, which are read after them.
    let scan_ids: Vec<Id> = codeplug.scan_lists.iter().map(|s| s.id.clone()).collect();
    for (channel, scan) in codeplug.channels.iter_mut().zip(reader.scan_refs(&rdt)) {
        channel.scan.scan_list = scan.and_then(|i| scan_ids.get(i).cloned());
    }

    let mut kept = BTreeMap::new();
    kept.insert(KEY_FILE_NAME.to_string(), file.name().to_string());
    kept.insert(KEY_SETTINGS.to_string(), hex(&rdt.settings));
    kept.insert(KEY_SECTION_A.to_string(), hex(&rdt.section_a));
    kept.insert(KEY_MID.to_string(), hex(&rdt.mid));
    kept.insert(KEY_REST.to_string(), hex(&rdt.rest));
    if !vfos.is_empty() {
        kept.insert(KEY_VFO.to_string(), vfos);
    }
    if rdt.talkgroup_end != 0 {
        kept.insert(KEY_TALKGROUP_END.to_string(), rdt.talkgroup_end.to_string());
    }
    codeplug.extras = own_extras(model, kept);
    Ok(codeplug)
}

fn own_extras(model: &Model, values: BTreeMap<String, String>) -> Extras {
    let mut extras = Extras::new();
    if !values.is_empty() {
        extras.insert(model.info.id.to_string(), values);
    }
    extras
}

/// VFO records as kept in extras: `<fixed part and tail>/<name>` in hex, comma-separated.
pub(super) fn vfo_text(records: &[&ChannelRecord]) -> String {
    records
        .iter()
        .map(|c| format!("{}{}/{}", hex(&c.fixed), hex(&c.tail), hex(&c.name)))
        .collect::<Vec<_>>()
        .join(",")
}

struct Reader<'a> {
    model: &'a Model,
    file: &'a str,
    diags: &'a mut Diagnostics,
}

/// Where an item is, for diagnostics.
struct Here<'a> {
    kind: ItemKind,
    id: &'a Id,
    name: &'a str,
    /// The item's number as the CPS shows it.
    number: u64,
}

impl Reader<'_> {
    fn diag(&self, here: &Here, code: Code, field: &str, message: String) -> Diagnostic {
        Diagnostic::new(code, message)
            .file(self.file)
            .line(here.number)
            .item(here.kind, here.id.as_str(), here.name)
            .field(field)
    }

    fn provenance(&self, number: u64) -> Option<Provenance> {
        Some(Provenance {
            driver: self.model.info.id.to_string(),
            file: self.file.to_string(),
            line: number,
        })
    }

    /// A DMR ID; 0 (no ID) is not one, so it is replaced by 1 and reported.
    fn dmr_number(
        &mut self,
        value: u32,
        kind: ItemKind,
        id: &Id,
        name: &str,
        i: usize,
    ) -> DmrNumber {
        DmrNumber::new(value).unwrap_or_else(|problem| {
            let here = Here {
                kind,
                id,
                name,
                number: i as u64 + 1,
            };
            let d = self
                .diag(
                    &here,
                    Code::InvalidValue,
                    "number",
                    format!("{}; 1 is used", problem.0),
                )
                .change(value.to_string(), "1")
                .help("Enter the right DMR ID in the CPS.");
            self.diags.push(d);
            DmrNumber::ALL_CALL.min(DmrNumber::new(1).unwrap_or(DmrNumber::ALL_CALL))
        })
    }

    fn radio_ids(&mut self, rdt: &RdtFile) -> Vec<RadioId> {
        let mut ids = IdAllocator::new();
        let mut result = Vec::new();
        for (i, record) in rdt.radio_ids.iter().enumerate() {
            let name = name_text(&record.name);
            let id = ids.allocate(&name, "radio-id");
            let number = self.dmr_number(record.number, ItemKind::RadioId, &id, &name, i);
            result.push(RadioId {
                id,
                name,
                number,
                provenance: self.provenance(i as u64 + 1),
                extras: Extras::new(),
            });
        }
        result
    }

    fn talkgroups(&mut self, rdt: &RdtFile) -> Vec<Talkgroup> {
        let mut ids = IdAllocator::new();
        let mut result = Vec::new();
        for (i, record) in rdt.talkgroups.iter().enumerate() {
            let name = record
                .strings
                .first()
                .map(|s| name_text(s))
                .unwrap_or_default();
            let id = ids.allocate(&name, "tg");
            let here = Here {
                kind: ItemKind::Talkgroup,
                id: &id,
                name: &name,
                number: i as u64 + 1,
            };
            let mut kept = BTreeMap::new();
            let call_type = match record.flags & FLAG_TYPE_MASK {
                FLAG_GROUP => CallType::Group,
                FLAG_ALL_CALL => CallType::AllCall,
                0 => CallType::Private,
                _ => {
                    let d = self
                        .diag(
                            &here,
                            Code::InvalidValue,
                            "call_type",
                            format!(
                                "The talkgroup's call type (flags {:#04x}) is not one plungle knows; it is read as a group call",
                                record.flags
                            ),
                        )
                        .change(format!("{:#04x}", record.flags), "Group Call");
                    self.diags.push(d);
                    CallType::Group
                }
            };
            let alert = record.flags & FLAG_ALERT != 0;
            if record.flags != talkgroup_flags(call_type, alert) {
                kept.insert(KEY_FLAGS.to_string(), format!("{:02x}", record.flags));
            }
            for (n, text) in record.strings.iter().enumerate().skip(1) {
                if !text.is_empty() {
                    kept.insert(format!("text {}", n + 1), name_text(text));
                }
            }
            let number = self.dmr_number(record.number, ItemKind::Talkgroup, &id, &name, i);
            result.push(Talkgroup {
                id,
                name,
                number,
                call_type,
                alert,
                provenance: self.provenance(i as u64 + 1),
                extras: own_extras(self.model, kept),
            });
        }
        result
    }

    fn rx_groups(&mut self, rdt: &RdtFile, talkgroups: &[Talkgroup]) -> Vec<TalkgroupList> {
        let mut ids = IdAllocator::new();
        let mut result = Vec::new();
        for (i, record) in rdt.rx_groups.iter().enumerate() {
            let name = name_text(&record.name);
            let id = ids.allocate(&name, "rx-group");
            // Positions were checked by the layout reader.
            let members = record
                .members
                .iter()
                .filter_map(|&m| talkgroups.get(usize::from(m)).map(|t| t.id.clone()))
                .collect();
            result.push(TalkgroupList {
                id,
                name,
                talkgroups: members,
                provenance: self.provenance(i as u64 + 1),
                extras: Extras::new(),
            });
        }
        result
    }

    /// The channels, the slot number of each, and the VFO records as kept text.
    fn channels(
        &mut self,
        rdt: &RdtFile,
        codeplug: &Codeplug,
    ) -> (Vec<Channel>, HashMap<u16, Id>, String) {
        let mut ids = IdAllocator::new();
        let mut channels = Vec::new();
        let mut slots = HashMap::new();
        let mut vfos = Vec::new();
        let defaults = [
            super::read::default_record(self.model, false),
            super::read::default_record(self.model, true),
        ];
        let mut previous: Option<u16> = None;
        for record in &rdt.channels {
            let slot = record.slot();
            if slot >= FIRST_VFO_SLOT {
                vfos.push(record);
                continue;
            }
            let expected = previous.map_or(0, |p| p + 1);
            previous = Some(slot);
            if let Some(mut channel) = self.channel(record, codeplug, &mut ids, &defaults) {
                if slot != expected {
                    channel
                        .extras
                        .entry(self.model.info.id.to_string())
                        .or_default()
                        .insert(KEY_SLOT.to_string(), slot.to_string());
                }
                slots.insert(slot, channel.id.clone());
                channels.push(channel);
            }
        }
        (channels, slots, vfo_text(&vfos))
    }

    /// The scan list position each channel names (in the order of the channels read).
    fn scan_refs(&mut self, rdt: &RdtFile) -> Vec<Option<usize>> {
        rdt.channels
            .iter()
            .filter(|c| {
                c.slot() < FIRST_VFO_SLOT && channel_type(byte(&c.fixed, at::TYPE)).is_some()
            })
            .map(|c| {
                let value = byte(&c.fixed, at::SCAN_LIST);
                (value != NO_SCAN_LIST && usize::from(value) < rdt.scan_lists.len())
                    .then_some(usize::from(value))
            })
            .collect()
    }

    fn channel(
        &mut self,
        record: &ChannelRecord,
        codeplug: &Codeplug,
        ids: &mut IdAllocator,
        defaults: &[Option<Vec<u8>>; 2],
    ) -> Option<Channel> {
        let f = &record.fixed;
        let name = name_text(&record.name);
        let number = u64::from(record.slot()) + 1;
        let Some(kind) = channel_type(byte(f, at::TYPE)) else {
            self.diags.push(
                Diagnostic::new(
                    Code::RecordSkipped,
                    format!(
                        "Channel \"{name}\" was skipped: its channel type ({}) is not one plungle knows",
                        byte(f, at::TYPE)
                    ),
                )
                .file(self.file)
                .line(number)
                .help("Check the channel type in the CPS; please report the file if the channel looks normal there."),
            );
            return None;
        };
        let id = ids.allocate(&name, "ch");
        let here = Here {
            kind: ItemKind::Channel,
            id: &id,
            name: &name,
            number,
        };
        let digital = kind.tx_digital();
        let rx = Frequency::from_hz(u64::from(u32_at(f, at::RX)) * 10);
        let offset = Frequency::from_hz(u64::from(u32_at(f, at::OFFSET)) * 10);
        let mut rx_only = false;
        let tx = match byte(f, at::DIRECTION) {
            0 if offset.hz() == 0 || offset == rx => Some(rx),
            1 => Some(Frequency::from_hz(rx.hz() + offset.hz())),
            2 => rx.hz().checked_sub(offset.hz()).map(Frequency::from_hz),
            _ => None,
        };
        let tx = tx.unwrap_or_else(|| {
            let d = self
                .diag(
                    &here,
                    Code::InvalidValue,
                    "tx_frequency",
                    format!(
                        "The transmit frequency cannot be worked out (offset direction {}, offset {offset}); the channel is made receive-only, to be safe",
                        byte(f, at::DIRECTION)
                    ),
                )
                .help("Check the channel's transmit frequency in the CPS.");
            self.diags.push(d);
            rx_only = true;
            rx
        });

        let power = match POWER_LEVELS.get(usize::from(byte(f, at::POWER))) {
            Some((_, mw)) => Power::Milliwatts(*mw),
            None => {
                let d = self.diag(
                    &here,
                    Code::InvalidValue,
                    "power",
                    format!("The power level ({}) is not Low, Mid, High or Turbo; the radio's default is used", byte(f, at::POWER)),
                );
                self.diags.push(d);
                Power::Default
            }
        };
        rx_only |= match byte(f, at::PTT_PROHIBIT) {
            0 => false,
            1 => true,
            other => {
                let d = self.diag(
                    &here,
                    Code::InvalidValue,
                    "rx_only",
                    format!("PTT Prohibit has the unknown value {other}; the channel is made receive-only, to be safe"),
                );
                self.diags.push(d);
                true
            }
        };
        let tx_permit = match (digital, byte(f, at::PERMIT)) {
            (_, 0) => TxPermit::Always,
            (false, 1) => TxPermit::DifferentTone,
            (false, 2) | (true, 1) => TxPermit::ChannelFree,
            (true, 2) => TxPermit::DifferentColorCode,
            (true, 3) => TxPermit::SameColorCode,
            (_, other) => {
                let d = self.diag(
                    &here,
                    Code::InvalidValue,
                    "tx_permit",
                    format!("Busy Lock/TX Permit has the unknown value {other}; channel free is used (transmit only when the channel is clear), to be safe"),
                );
                self.diags.push(d);
                TxPermit::ChannelFree
            }
        };

        if kind.is_mixed() {
            let d = self
                .diag(
                    &here,
                    Code::UnsupportedFeature,
                    "mode",
                    format!(
                        "The channel receives both analog and digital; plungle keeps only the transmit mode ({})",
                        if digital { "DMR" } else { "analog FM" }
                    ),
                )
                .help("Other radios get a plain analog or digital channel; the mixed mode is kept when writing this driver's file again.");
            self.diags.push(d);
        }
        let mode = if digital {
            self.dmr(f, &here, codeplug)
        } else {
            self.fm(f, &here)
        };

        // What the model does not hold is kept, unless it is what a new channel gets anyway.
        let positions = modeled_positions(f, digital, kind.is_mixed());
        let own = masked(f, &record.tail, &positions);
        let default = defaults
            .get(usize::from(digital))
            .and_then(|d| d.as_ref())
            .map(|d| masked(d, &[], &positions));
        let mut kept = BTreeMap::new();
        if default.as_ref() != Some(&own) {
            kept.insert(KEY_RECORD.to_string(), hex(&own));
        }
        Some(Channel {
            id,
            name,
            rx_frequency: rx,
            tx_frequency: tx,
            rx_only,
            power,
            tx_timeout: Timeout::Default,
            tx_permit,
            scan: ChannelScan::default(),
            mode,
            provenance: self.provenance(number),
            extras: own_extras(self.model, kept),
        })
    }

    fn fm(&mut self, f: &[u8], here: &Here) -> Mode {
        let bandwidth = match byte(f, at::BANDWIDTH) {
            0 => FmSettings::NARROW,
            1 => FmSettings::WIDE,
            other => {
                let d = self.diag(
                    here,
                    Code::InvalidValue,
                    "bandwidth",
                    format!("The bandwidth has the unknown value {other}; 25 kHz is used"),
                );
                self.diags.push(d);
                FmSettings::WIDE
            }
        };
        let custom = u16_at(f, at::CUSTOM_CTCSS);
        let file = self.file;
        let read_tone = |base: usize, field: &str, diags: &mut Diagnostics| match tone(
            byte(f, base),
            byte(f, base + 1),
            u16_at(f, base + 2),
            custom,
        ) {
            Ok(t) => t,
            Err(problem) => {
                diags.push(
                    Diagnostic::new(Code::InvalidValue, format!("{problem}; no tone is used"))
                        .file(file)
                        .line(here.number)
                        .item(here.kind, here.id.as_str(), here.name)
                        .field(field),
                );
                None
            }
        };
        let usage = tone_use(f);
        let rx_tone = if usage.decode {
            read_tone(at::DECODE, "rx_tone", self.diags)
        } else {
            if byte(f, at::DECODE) != TONE_OFF {
                let d = self
                    .diag(
                        here,
                        Code::InvalidValue,
                        "rx_tone",
                        "The channel has a decode tone, but its squelch mode is Carrier, so the radio does not use the tone; no receive tone is used".to_string(),
                    )
                    .help("Set Squelch Mode to CTCSS/DCS in the CPS if the tone is wanted.");
                self.diags.push(d);
            }
            None
        };
        let tx_tone = read_tone(at::ENCODE, "tx_tone", self.diags);
        Mode::Fm(FmSettings {
            bandwidth,
            squelch: Squelch::Default,
            rx_tone,
            tx_tone,
        })
    }

    fn dmr(&mut self, f: &[u8], here: &Here, codeplug: &Codeplug) -> Mode {
        let color_code = ColorCode::new(byte(f, at::COLOR_CODE)).unwrap_or_else(|_| {
            let d = self.diag(
                here,
                Code::InvalidValue,
                "color_code",
                format!(
                    "The color code {} is not 0-15; 1 is used",
                    byte(f, at::COLOR_CODE)
                ),
            );
            self.diags.push(d);
            ColorCode::new(1).unwrap_or_default()
        });
        let timeslot = if byte(f, at::TIMESLOT) == 1 {
            Timeslot::Two
        } else {
            Timeslot::One
        };
        let contact = usize::from(u16_at(f, at::CONTACT));
        let talkgroup = codeplug.talkgroups.get(contact).map(|t| t.id.clone());
        if talkgroup.is_none() && !codeplug.talkgroups.is_empty() {
            let d = self.diag(
                here,
                Code::UnresolvedReference,
                "talkgroup",
                format!(
                    "The channel names contact number {}, which does not exist; it has no contact",
                    contact + 1
                ),
            );
            self.diags.push(d);
        }
        let list = usize::from(byte(f, at::RX_GROUP));
        let talkgroup_list = match list {
            0 => None,
            n => {
                let found = codeplug.talkgroup_lists.get(n - 1).map(|l| l.id.clone());
                if found.is_none() {
                    let d = self.diag(
                        here,
                        Code::UnresolvedReference,
                        "talkgroup_list",
                        format!("The channel names RX group list number {n}, which does not exist; it has none"),
                    );
                    self.diags.push(d);
                }
                found
            }
        };
        let radio = usize::from(u16_at(f, at::RADIO_ID));
        let radio_id = codeplug.radio_ids.get(radio).map(|r| r.id.clone());
        Mode::Dmr(DmrSettings {
            timeslot,
            color_code,
            talkgroup,
            talkgroup_list,
            radio_id,
        })
    }

    fn scan_lists(&mut self, rdt: &RdtFile, slots: &HashMap<u16, Id>) -> Vec<ScanList> {
        let mut ids = IdAllocator::new();
        let default_settings = template_scan_settings(self.model);
        let mut result = Vec::new();
        for (i, record) in rdt.scan_lists.iter().enumerate() {
            let name = name_text(&record.name);
            let id = ids.allocate(&name, "scan");
            let mut kept = BTreeMap::new();
            if Some(&record.settings) != default_settings.as_ref() {
                kept.insert(KEY_SCAN_SETTINGS.to_string(), hex(&record.settings));
            }
            let members = record
                .members
                .iter()
                .filter_map(|m| slots.get(&m.slot).cloned())
                .collect();
            result.push(ScanList {
                id,
                name,
                channels: members,
                provenance: self.provenance(i as u64 + 1),
                extras: own_extras(self.model, kept),
            });
        }
        result
    }

    fn zones(&mut self, rdt: &RdtFile, slots: &HashMap<u16, Id>) -> Vec<Zone> {
        let mut ids = IdAllocator::new();
        let mut result = Vec::new();
        for (i, record) in rdt.zones.iter().enumerate() {
            let name = name_text(&record.name);
            let id = ids.allocate(&name, "zone");
            let members: Vec<Id> = record
                .members
                .iter()
                .filter_map(|m| slots.get(m).cloned())
                .collect();
            // A and B default to the first member when written; other choices are kept by
            // channel id (or slot number if the slot is empty).
            let mut kept = BTreeMap::new();
            for (key, slot) in [(KEY_ZONE_A, record.a), (KEY_ZONE_B, record.b)] {
                let channel = slots.get(&slot);
                if channel != members.first() {
                    let value = channel.map_or_else(|| format!("slot {slot}"), |c| c.to_string());
                    kept.insert(key.to_string(), value);
                }
            }
            if record.hide != 0 {
                kept.insert(KEY_HIDE.to_string(), record.hide.to_string());
            }
            result.push(Zone {
                id,
                name,
                channels: members,
                provenance: self.provenance(i as u64 + 1),
                extras: own_extras(self.model, kept),
            });
        }
        result
    }
}

/// The scan list settings a new list gets: the template's first list's, else the D878UV CPS
/// defaults (look back 2.0/3.0 s, dropout 3.1 s, dwell 3.1 s).
pub(super) fn template_scan_settings(model: &Model) -> Option<Vec<u8>> {
    let file = layout::parse(model.template, &model.layout).ok()?;
    file.scan_lists.first().map(|s| s.settings.clone())
}
