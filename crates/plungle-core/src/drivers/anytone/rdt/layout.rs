//! The byte layout of an `.rdt` file: reading it into records and writing records back.
//!
//! This module knows where things are, not what they mean (that is [`super::read`] and
//! [`super::write`]). The layout is documented, with the evidence for each part, in
//! `docs/radios/anytone_rdt.md`. In short, after a 9-byte container header (revision string and
//! length) the file is a sequence of variable-length sections:
//!
//! ```text
//! settings (opaque) | A (opaque) | channels | radio IDs | zones | scan lists |
//! address book count + talkgroups | G (opaque) | RX group lists | rest (opaque) | revision
//! ```
//!
//! The settings block holds variable-length texts (the welcome screen lines), so where the
//! channel part starts differs between files of the same revision. It is found by trying each
//! position and reading everything up to the RX group lists with strict checks (indexes in
//! order, members that exist, names of printable characters): only the real start passes all of
//! them. Records keep every byte plungle does not interpret, so writing an unchanged file
//! reproduces it exactly.

use super::bytes::{OutOfData, Reader, Writer};

/// Longest name of a channel, zone, scan list, radio ID, talkgroup or RX group list.
pub(super) const NAME_LEN: usize = 16;
/// Bytes of a channel record before its name.
pub(super) const CHANNEL_FIXED: usize = 48;
/// Slots 4000 and 4001 hold VFO A and B (shown as channels 4001 and 4002 in the CPS).
pub(super) const FIRST_VFO_SLOT: u16 = 4000;
/// Text fields of a talkgroup record (the first is the name).
pub(super) const TALKGROUP_STRINGS: usize = 6;

/// Where a zone's "hide" flag is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ZoneHide {
    /// One byte per zone after the last zone record.
    AfterList,
    /// One byte after each zone's name.
    AfterName,
    /// The revision has no such flag.
    Absent,
}

/// What differs between file revisions (see the table in `docs/radios/anytone_rdt.md`).
#[derive(Debug, Clone, Copy)]
pub(super) struct Layout {
    /// Bytes of a channel record after its name.
    pub channel_tail: usize,
    pub zone_hide: ZoneHide,
    /// Bytes of a scan list record between its name and its member count.
    pub scan_settings: usize,
    /// Length of section G (between talkgroups and RX group lists).
    pub mid_len: usize,
    /// The CPS writes the first zone that holds the channel into each scan list member's flag
    /// byte (D868UV); otherwise the byte is 0.
    pub scan_flag_is_zone: bool,
    /// For a channel without offset, the offset field holds the receive frequency (else 0).
    pub simplex_offset_is_rx: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ChannelRecord {
    /// The first 48 bytes, starting with the u16 slot number.
    pub fixed: Vec<u8>,
    pub name: Vec<u8>,
    /// The bytes after the name ([`Layout::channel_tail`] of them).
    pub tail: Vec<u8>,
}

impl ChannelRecord {
    pub(super) fn slot(&self) -> u16 {
        match self.fixed.as_slice() {
            [a, b, ..] => u16::from_le_bytes([*a, *b]),
            _ => 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RadioIdRecord {
    pub number: u32,
    pub name: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ZoneRecord {
    /// Channel slot numbers.
    pub members: Vec<u16>,
    /// The channels shown on side A and B when the zone is selected (slot numbers).
    pub a: u16,
    pub b: u16,
    pub name: Vec<u8>,
    pub hide: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ScanMember {
    pub flag: u8,
    pub slot: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ScanListRecord {
    pub name: Vec<u8>,
    /// Scan mode, priority channels, revert channel and the four timing bytes, unread.
    pub settings: Vec<u8>,
    pub members: Vec<ScanMember>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TalkgroupRecord {
    pub number: u32,
    /// Call type and call alert bits.
    pub flags: u8,
    /// [`TALKGROUP_STRINGS`] texts; the first is the name.
    pub strings: Vec<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RxGroupRecord {
    pub name: Vec<u8>,
    /// Talkgroup positions (0-based).
    pub members: Vec<u16>,
}

/// A whole file as records. Opaque parts are kept as bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RdtFile {
    /// From byte 9 (the model name) up to section A: the radio settings.
    pub settings: Vec<u8>,
    /// Section A (meaning unknown): its count byte and records.
    pub section_a: Vec<u8>,
    /// All channel records in slot order, VFO A/B last.
    pub channels: Vec<ChannelRecord>,
    pub radio_ids: Vec<RadioIdRecord>,
    pub zones: Vec<ZoneRecord>,
    pub scan_lists: Vec<ScanListRecord>,
    pub talkgroups: Vec<TalkgroupRecord>,
    /// The byte after the talkgroup records (0 in every file seen).
    pub talkgroup_end: u8,
    /// Section G (holds the FM broadcast list).
    pub mid: Vec<u8>,
    pub rx_groups: Vec<RxGroupRecord>,
    /// Everything after the RX group lists up to the closing revision string.
    pub rest: Vec<u8>,
}

/// Where in the file the earliest plausible start of section A is (the model name, version and
/// some settings come first in every revision seen).
const MIN_SETTINGS: usize = 0x40;
/// How far the settings block may reach (the welcome texts are at most 16 bytes each).
const MAX_SETTINGS: usize = 0x200;
/// The revision string at the start and end of the file, and the length field.
pub(super) const TAG_LEN: usize = 5;
const HEADER_LEN: usize = TAG_LEN + 4;

/// Why a file could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum LayoutError {
    /// Shorter than the fixed header and trailer.
    TooShort,
    /// The closing revision string is missing.
    NoTrailer,
    /// No position in the settings block starts a readable channel part.
    NotFound,
}

/// Reads a file of a known revision (the caller has checked the revision string and model).
/// The earliest start that reads is used: a later one may be the last zero byte of section A.
pub(super) fn parse(data: &[u8], layout: &Layout) -> Result<RdtFile, LayoutError> {
    if data.len() < HEADER_LEN + TAG_LEN {
        return Err(LayoutError::TooShort);
    }
    let body_end = data.len() - TAG_LEN;
    if data.get(..TAG_LEN) != data.get(body_end..) {
        return Err(LayoutError::NoTrailer);
    }
    let body = data.get(..body_end).ok_or(LayoutError::TooShort)?;
    let last_start = MAX_SETTINGS.min(body_end);
    for start in MIN_SETTINGS..last_start {
        if let Some(file) = parse_from(body, start, layout) {
            return Ok(file);
        }
    }
    Err(LayoutError::NotFound)
}

/// The length field at offset 5 (file length minus 14), as stored.
pub(super) fn stored_length(data: &[u8]) -> Option<u32> {
    let mut r = Reader::new(data, TAG_LEN);
    r.u32().ok()
}

/// Reads everything from section A at `start`, or `None` if any check fails.
fn parse_from(body: &[u8], start: usize, layout: &Layout) -> Option<RdtFile> {
    let mut r = Reader::new(body, start);
    if !read_section_a(&mut r).ok()? {
        return None;
    }
    let section_a = body.get(start..r.position())?.to_vec();
    let channels = read_channels(&mut r, layout).ok()??;
    let radio_ids = read_radio_ids(&mut r).ok()??;
    let slots: Vec<u16> = channels.iter().map(ChannelRecord::slot).collect();
    let zones = read_zones(&mut r, layout, &slots).ok()??;
    let scan_lists = read_scan_lists(&mut r, layout, &slots).ok()??;
    // The analog address book precedes the talkgroups. Its records were never seen (every
    // file has none), so a file with entries is not read.
    if r.u8().ok()? != 0 {
        return None;
    }
    let (talkgroups, talkgroup_end) = read_talkgroups(&mut r).ok()??;
    let mid = r.bytes(layout.mid_len).ok()?.to_vec();
    let rx_groups = read_rx_groups(&mut r, talkgroups.len()).ok()??;
    let rest = body.get(r.position()..)?.to_vec();
    Some(RdtFile {
        settings: body.get(HEADER_LEN..start)?.to_vec(),
        section_a,
        channels,
        radio_ids,
        zones,
        scan_lists,
        talkgroups,
        talkgroup_end,
        mid,
        rx_groups,
        rest,
    })
}

/// A record index that must equal the record's position.
fn index_matches(r: &mut Reader, position: usize) -> Result<bool, OutOfData> {
    Ok(usize::from(r.u8()?) == position)
}

/// Names hold printable characters (any byte from space up, except DEL).
fn printable(name: &[u8]) -> bool {
    name.iter().all(|&b| b >= 0x20 && b != 0x7f)
}

/// Section A: a count, then 8-byte records that start with their index. Returns whether it
/// looks right.
fn read_section_a(r: &mut Reader) -> Result<bool, OutOfData> {
    let count = usize::from(r.u8()?);
    for position in 0..count {
        if !index_matches(r, position)? {
            return Ok(false);
        }
        r.bytes(7)?;
    }
    Ok(true)
}

fn read_channels(r: &mut Reader, layout: &Layout) -> Result<Option<Vec<ChannelRecord>>, OutOfData> {
    let count = usize::from(r.u16()?);
    if count > usize::from(FIRST_VFO_SLOT) + 2 {
        return Ok(None);
    }
    let mut channels: Vec<ChannelRecord> = Vec::with_capacity(count);
    for _ in 0..count {
        let fixed = r.bytes(CHANNEL_FIXED)?.to_vec();
        let name = r.name(NAME_LEN)?.to_vec();
        let tail = r.bytes(layout.channel_tail)?.to_vec();
        let record = ChannelRecord { fixed, name, tail };
        let slot = record.slot();
        let after_previous = channels.last().is_none_or(|p| p.slot() < slot);
        let rx = Reader::new(&record.fixed, 2).u32()?;
        // 100 kHz to 1.3 GHz, in 10 Hz units: anything else is not a channel.
        let plausible = (10_000..=130_000_000).contains(&rx);
        if !after_previous || slot > FIRST_VFO_SLOT + 1 || !plausible || !printable(&record.name) {
            return Ok(None);
        }
        channels.push(record);
    }
    // The CPS always saves VFO A and B last; requiring them rules out runs of zero bytes in the
    // settings that would otherwise read as an empty codeplug.
    let slots: Vec<u16> = channels
        .iter()
        .rev()
        .take(2)
        .map(ChannelRecord::slot)
        .collect();
    if slots != [FIRST_VFO_SLOT + 1, FIRST_VFO_SLOT] {
        return Ok(None);
    }
    Ok(Some(channels))
}

fn read_radio_ids(r: &mut Reader) -> Result<Option<Vec<RadioIdRecord>>, OutOfData> {
    let count = usize::from(r.u8()?);
    let mut ids = Vec::with_capacity(count);
    for position in 0..count {
        if !index_matches(r, position)? {
            return Ok(None);
        }
        let number = r.u24()?;
        let name = r.name(NAME_LEN)?.to_vec();
        if !printable(&name) {
            return Ok(None);
        }
        ids.push(RadioIdRecord { number, name });
    }
    Ok(Some(ids))
}

fn read_zones(
    r: &mut Reader,
    layout: &Layout,
    slots: &[u16],
) -> Result<Option<Vec<ZoneRecord>>, OutOfData> {
    let count = usize::from(r.u8()?);
    let mut zones = Vec::with_capacity(count);
    for position in 0..count {
        if !index_matches(r, position)? {
            return Ok(None);
        }
        let members_count = usize::from(r.u8()?);
        let mut members = Vec::with_capacity(members_count);
        for _ in 0..members_count {
            members.push(r.u16()?);
        }
        let a = r.u16()?;
        let b = r.u16()?;
        let name = r.name(NAME_LEN)?.to_vec();
        let hide = match layout.zone_hide {
            ZoneHide::AfterName => r.u8()?,
            _ => 0,
        };
        if !printable(&name) || !members.iter().all(|m| slots.contains(m)) {
            return Ok(None);
        }
        zones.push(ZoneRecord {
            members,
            a,
            b,
            name,
            hide,
        });
    }
    if layout.zone_hide == ZoneHide::AfterList {
        for zone in &mut zones {
            zone.hide = r.u8()?;
        }
    }
    Ok(Some(zones))
}

fn read_scan_lists(
    r: &mut Reader,
    layout: &Layout,
    slots: &[u16],
) -> Result<Option<Vec<ScanListRecord>>, OutOfData> {
    let count = usize::from(r.u8()?);
    let mut lists = Vec::with_capacity(count);
    for position in 0..count {
        if !index_matches(r, position)? {
            return Ok(None);
        }
        let name = r.name(NAME_LEN)?.to_vec();
        let settings = r.bytes(layout.scan_settings)?.to_vec();
        let members_count = usize::from(r.u8()?);
        let mut members = Vec::with_capacity(members_count);
        for _ in 0..members_count {
            let flag = r.u8()?;
            let slot = r.u16()?;
            members.push(ScanMember { flag, slot });
        }
        if !printable(&name) || !members.iter().all(|m| slots.contains(&m.slot)) {
            return Ok(None);
        }
        lists.push(ScanListRecord {
            name,
            settings,
            members,
        });
    }
    Ok(Some(lists))
}

/// Talkgroups: a u24 byte count, the records, and one more byte that the count includes.
fn read_talkgroups(r: &mut Reader) -> Result<Option<(Vec<TalkgroupRecord>, u8)>, OutOfData> {
    let size = usize::try_from(r.u24()?).map_err(|_| OutOfData)?;
    let Some(records_end) = (r.position() + size).checked_sub(1) else {
        return Ok(None);
    };
    let mut talkgroups = Vec::new();
    while r.position() < records_end {
        let number = r.u24()?;
        let position = usize::from(r.u16()?);
        let flags = r.u8()?;
        let strings = r.packed_strings(TALKGROUP_STRINGS, 2 * NAME_LEN)?;
        let name_fits = strings.first().is_some_and(|n| n.len() <= NAME_LEN);
        if position != talkgroups.len() + 1 || !name_fits {
            return Ok(None);
        }
        talkgroups.push(TalkgroupRecord {
            number,
            flags,
            strings,
        });
    }
    if r.position() != records_end {
        return Ok(None);
    }
    let end = r.u8()?;
    Ok(Some((talkgroups, end)))
}

fn read_rx_groups(
    r: &mut Reader,
    talkgroups: usize,
) -> Result<Option<Vec<RxGroupRecord>>, OutOfData> {
    let count = usize::from(r.u8()?);
    let mut groups = Vec::with_capacity(count);
    for position in 0..count {
        if !index_matches(r, position)? {
            return Ok(None);
        }
        let name = r.name_with_nul(NAME_LEN)?.to_vec();
        let members_count = usize::from(r.u8()?);
        let mut members = Vec::with_capacity(members_count);
        for _ in 0..members_count {
            members.push(r.u16()?);
        }
        let known = members.iter().all(|&m| usize::from(m) < talkgroups);
        if !printable(&name) || !known {
            return Ok(None);
        }
        groups.push(RxGroupRecord { name, members });
    }
    Ok(Some(groups))
}

/// Writes a file. `tag` is the revision string. Counts the format cannot hold (more than 255
/// zones, ...) must have been limited by the caller; they are cut here as a last resort.
pub(super) fn serialize(tag: &[u8], file: &RdtFile, layout: &Layout) -> Vec<u8> {
    let mut w = Writer::default();
    w.bytes(&file.settings);
    w.bytes(&file.section_a);

    w.u16(u16::try_from(file.channels.len()).unwrap_or(u16::MAX));
    for c in file.channels.iter().take(usize::from(u16::MAX)) {
        w.bytes(&c.fixed);
        w.name(&c.name, NAME_LEN);
        w.bytes(&c.tail);
    }

    let radio_ids = limited(&file.radio_ids);
    w.u8(count_u8(radio_ids));
    for (i, id) in radio_ids.iter().enumerate() {
        w.u8(count_u8_of(i));
        w.u24(id.number);
        w.name(&id.name, NAME_LEN);
    }

    let zones = limited(&file.zones);
    w.u8(count_u8(zones));
    for (i, zone) in zones.iter().enumerate() {
        w.u8(count_u8_of(i));
        let members = limited(&zone.members);
        w.u8(count_u8(members));
        for m in members {
            w.u16(*m);
        }
        w.u16(zone.a);
        w.u16(zone.b);
        w.name(&zone.name, NAME_LEN);
        if layout.zone_hide == ZoneHide::AfterName {
            w.u8(zone.hide);
        }
    }
    if layout.zone_hide == ZoneHide::AfterList {
        for zone in zones {
            w.u8(zone.hide);
        }
    }

    let scan_lists = limited(&file.scan_lists);
    w.u8(count_u8(scan_lists));
    for (i, list) in scan_lists.iter().enumerate() {
        w.u8(count_u8_of(i));
        w.name(&list.name, NAME_LEN);
        w.bytes(&list.settings);
        let members = limited(&list.members);
        w.u8(count_u8(members));
        for m in members {
            w.u8(m.flag);
            w.u16(m.slot);
        }
    }

    w.u8(0); // analog address book: no entries
    let mut records = Writer::default();
    for (i, tg) in file
        .talkgroups
        .iter()
        .take(usize::from(u16::MAX) - 1)
        .enumerate()
    {
        records.u24(tg.number);
        records.u16(u16::try_from(i + 1).unwrap_or(u16::MAX));
        records.u8(tg.flags);
        records.packed_strings(&tg.strings);
    }
    w.u24(u32::try_from(records.out.len() + 1).unwrap_or(0));
    w.bytes(&records.out);
    w.u8(file.talkgroup_end);
    w.bytes(&file.mid);

    let rx_groups = limited(&file.rx_groups);
    w.u8(count_u8(rx_groups));
    for (i, group) in rx_groups.iter().enumerate() {
        w.u8(count_u8_of(i));
        w.name_with_nul(&group.name, NAME_LEN);
        let members = limited(&group.members);
        w.u8(count_u8(members));
        for m in members {
            w.u16(*m);
        }
    }
    w.bytes(&file.rest);

    // Container: revision, length (file length minus 14), body, revision again.
    let mut out = Vec::with_capacity(w.out.len() + HEADER_LEN + TAG_LEN);
    out.extend_from_slice(tag);
    let length = u32::try_from(w.out.len()).unwrap_or(u32::MAX);
    out.extend_from_slice(&length.to_le_bytes());
    out.extend_from_slice(&w.out);
    out.extend_from_slice(tag);
    out
}

/// At most 255 items (a u8 count).
fn limited<T>(items: &[T]) -> &[T] {
    items.get(..255).unwrap_or(items)
}

fn count_u8<T>(items: &[T]) -> u8 {
    u8::try_from(items.len()).unwrap_or(u8::MAX)
}

fn count_u8_of(index: usize) -> u8 {
    u8::try_from(index).unwrap_or(u8::MAX)
}

#[cfg(test)]
mod tests {
    use super::super::MODELS;
    use super::*;

    /// The first start that reads is the real one; a later one can only be the last zero byte
    /// of section A, read as an empty section A.
    #[test]
    fn the_first_start_that_reads_is_section_a() {
        let expected = [0xf0, 0xf0, 0xed, 0xee, 0xe8];
        for (model, expected) in MODELS.iter().zip(expected) {
            let body = &model.template[..model.template.len() - TAG_LEN];
            let starts: Vec<usize> = (MIN_SETTINGS..MAX_SETTINGS)
                .filter(|&s| parse_from(body, s, &model.layout).is_some())
                .collect();
            assert_eq!(starts.first(), Some(&expected), "{}", model.info.id);
            let a_len = parse_from(body, expected, &model.layout)
                .unwrap()
                .section_a
                .len();
            for other in &starts[1..] {
                assert!(*other < expected + a_len, "{}: {other:x}", model.info.id);
            }
        }
    }

    #[test]
    fn every_sample_reads_and_writes_back_unchanged() {
        for model in MODELS {
            let file = parse(model.template, &model.layout).unwrap();
            assert_eq!(
                serialize(model.tag, &file, &model.layout),
                model.template,
                "{}",
                model.info.id
            );
        }
    }
}
