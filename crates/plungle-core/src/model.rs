//! The shared, device-agnostic codeplug model.
//!
//! This is what every driver reads into and writes from, and what plungle JSON serializes.
//! Items reference each other by [`Id`] (never by name), so names can be duplicated, empty,
//! renamed, or shortened without breaking references. Item order is list order.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::diagnostics::ItemKind;
use crate::values::{ColorCode, DmrNumber, Frequency, Power, Squelch, Timeout, Timeslot, Tone};

/// Version of the plungle JSON schema written by this build. Increase it (and add a migration
/// in `json.rs`) whenever the serialized form changes incompatibly.
pub const FORMAT_VERSION: u32 = 1;

/// A stable identifier for an item, unique within its kind. Generated from the item's name on
/// import (see [`IdAllocator`]); users may edit it by hand.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Id(String);

impl Id {
    pub fn new(id: impl Into<String>) -> Self {
        Id(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Turns names into readable, unique ids ("Local 2m Simplex" → "local-2m-simplex", then
/// "local-2m-simplex-2" for a second item with the same name). Use one allocator per item kind.
#[derive(Debug, Default)]
pub struct IdAllocator {
    used: HashSet<String>,
    /// For each slug, the next "-N" suffix to try, so many items with the same name don't make
    /// allocation quadratic (40,000 identical names would otherwise take about a minute).
    next_suffix: HashMap<String, u32>,
}

impl IdAllocator {
    /// Maximum length of the slug part of an id (before any "-N" suffix).
    const MAX_SLUG: usize = 40;

    pub fn new() -> Self {
        IdAllocator::default()
    }

    /// Reserves an existing id so it is not handed out again. Returns false if it was taken.
    pub fn reserve(&mut self, id: &Id) -> bool {
        self.used.insert(id.0.clone())
    }

    /// Allocates a unique id derived from `name`; `fallback` is used when the name has no
    /// letters or digits (e.g. "ch" gives "ch", "ch-2", ...).
    pub fn allocate(&mut self, name: &str, fallback: &str) -> Id {
        let mut slug = slugify(name);
        if slug.is_empty() {
            slug = slugify(fallback);
        }
        if slug.is_empty() {
            slug = "item".to_string();
        }
        let mut candidate = slug.clone();
        let next = self.next_suffix.entry(slug.clone()).or_insert(2);
        while self.used.contains(&candidate) {
            candidate = format!("{slug}-{next}");
            *next = next.saturating_add(1);
        }
        self.used.insert(candidate.clone());
        Id(candidate)
    }
}

/// Lowercase ASCII letters and digits, other runs of characters collapsed to a single '-'.
/// Non-ASCII letters are transliterated where simple (é → e), otherwise dropped.
fn slugify(name: &str) -> String {
    let mut out = String::new();
    let mut pending_dash = false;
    for c in name.chars().flat_map(fold_char) {
        if c.is_ascii_alphanumeric() {
            if pending_dash && !out.is_empty() {
                out.push('-');
            }
            pending_dash = false;
            out.push(c.to_ascii_lowercase());
        } else {
            pending_dash = true;
        }
        if out.len() >= IdAllocator::MAX_SLUG {
            break;
        }
    }
    out
}

/// Best-effort ASCII folding for common accented Latin letters.
fn fold_char(c: char) -> Vec<char> {
    let folded = match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' => 'a',
        'ç' | 'Ç' => 'c',
        'è' | 'é' | 'ê' | 'ë' | 'È' | 'É' | 'Ê' | 'Ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' | 'Ì' | 'Í' | 'Î' | 'Ï' => 'i',
        'ñ' | 'Ñ' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø' => 'o',
        'ù' | 'ú' | 'û' | 'ü' | 'Ù' | 'Ú' | 'Û' | 'Ü' => 'u',
        'ý' | 'ÿ' | 'Ý' => 'y',
        'ß' => return vec!['s', 's'],
        other => other,
    };
    vec![folded]
}

/// Where an item came from (for diagnostics and debugging). Optional in JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Provenance {
    pub driver: String,
    pub file: String,
    pub line: u64,
}

/// Driver-specific data the model doesn't cover, so a same-driver round trip can preserve it.
/// Keyed by driver id, then by the driver's own field (usually the CPS column name).
pub type Extras = BTreeMap<String, BTreeMap<String, String>>;

/// Who may transmit when (a.k.a. TX admit, busy lock, TX permit).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TxPermit {
    #[default]
    Always,
    /// Only when no carrier is present.
    ChannelFree,
    /// Analog: only when the received tone/code differs from ours (or no carrier).
    DifferentTone,
    /// DMR: only when the received color code matches ours.
    SameColorCode,
    /// DMR: only when the received color code differs from ours.
    DifferentColorCode,
}

/// Scan behavior of a channel.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelScan {
    /// Skip this channel when scanning its zone.
    #[serde(default, skip_serializing_if = "is_false")]
    pub skip_zone: bool,
    /// Skip this channel when scanning all channels.
    #[serde(default, skip_serializing_if = "is_false")]
    pub skip_all: bool,
    /// The scan list this channel scans when scan starts on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan_list: Option<Id>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// Analog FM channel settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FmSettings {
    /// Channel bandwidth (12.5 kHz narrow, 25 kHz wide, occasionally 20 kHz).
    pub bandwidth: Frequency,
    #[serde(default)]
    pub squelch: Squelch,
    /// Tone/code required to open squelch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rx_tone: Option<Tone>,
    /// Tone/code sent while transmitting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tx_tone: Option<Tone>,
}

impl FmSettings {
    pub const NARROW: Frequency = Frequency::from_hz(12_500);
    pub const WIDE: Frequency = Frequency::from_hz(25_000);
}

/// AM channel settings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AmSettings {
    #[serde(default)]
    pub squelch: Squelch,
}

/// DMR channel settings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DmrSettings {
    pub timeslot: Timeslot,
    pub color_code: ColorCode,
    /// The talkgroup (contact) transmitted to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub talkgroup: Option<Id>,
    /// The receive group list (talkgroups monitored).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub talkgroup_list: Option<Id>,
    /// The radio ID used on this channel (None: the radio's default ID).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radio_id: Option<Id>,
}

/// Mode-specific settings. Exactly one mode per channel, so an FM channel cannot carry DMR data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum Mode {
    Fm(FmSettings),
    Am(AmSettings),
    Dmr(DmrSettings),
}

impl Mode {
    pub fn kind(&self) -> ModeKind {
        match self {
            Mode::Fm(_) => ModeKind::Fm,
            Mode::Am(_) => ModeKind::Am,
            Mode::Dmr(_) => ModeKind::Dmr,
        }
    }
}

/// Just the mode, without its settings (for driver capability lists).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModeKind {
    Fm,
    Am,
    Dmr,
}

impl fmt::Display for ModeKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ModeKind::Fm => "FM",
            ModeKind::Am => "AM",
            ModeKind::Dmr => "DMR",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Channel {
    pub id: Id,
    pub name: String,
    pub rx_frequency: Frequency,
    /// Kept even for RX-only channels, since CPSs keep it.
    pub tx_frequency: Frequency,
    #[serde(default, skip_serializing_if = "is_false")]
    pub rx_only: bool,
    #[serde(default)]
    pub power: Power,
    #[serde(default)]
    pub tx_timeout: Timeout,
    #[serde(default)]
    pub tx_permit: TxPermit,
    #[serde(default)]
    pub scan: ChannelScan,
    #[serde(flatten)]
    pub mode: Mode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<Provenance>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extras: Extras,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Zone {
    pub id: Id,
    pub name: String,
    pub channels: Vec<Id>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<Provenance>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extras: Extras,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanList {
    pub id: Id,
    pub name: String,
    pub channels: Vec<Id>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<Provenance>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extras: Extras,
}

/// DMR call type of a talkgroup/contact.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CallType {
    #[default]
    Group,
    Private,
    AllCall,
}

/// A DMR talkgroup or private contact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Talkgroup {
    pub id: Id,
    pub name: String,
    pub number: DmrNumber,
    #[serde(default)]
    pub call_type: CallType,
    /// Ring/alert on incoming calls.
    #[serde(default, skip_serializing_if = "is_false")]
    pub alert: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<Provenance>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extras: Extras,
}

/// A DMR receive group list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TalkgroupList {
    pub id: Id,
    pub name: String,
    pub talkgroups: Vec<Id>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<Provenance>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extras: Extras,
}

/// One of the radio's own DMR IDs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadioId {
    pub id: Id,
    pub name: String,
    pub number: DmrNumber,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<Provenance>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extras: Extras,
}

/// A complete codeplug.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Codeplug {
    /// Schema version (see [`FORMAT_VERSION`]).
    pub plungle_format: u32,
    /// Driver id the codeplug was imported from, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default)]
    pub channels: Vec<Channel>,
    #[serde(default)]
    pub zones: Vec<Zone>,
    #[serde(default)]
    pub scan_lists: Vec<ScanList>,
    #[serde(default)]
    pub talkgroups: Vec<Talkgroup>,
    #[serde(default)]
    pub talkgroup_lists: Vec<TalkgroupList>,
    #[serde(default)]
    pub radio_ids: Vec<RadioId>,
    /// Driver-specific settings not covered by the model.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extras: Extras,
}

impl Default for Codeplug {
    fn default() -> Self {
        Codeplug {
            plungle_format: FORMAT_VERSION,
            source: None,
            channels: Vec::new(),
            zones: Vec::new(),
            scan_lists: Vec::new(),
            talkgroups: Vec::new(),
            talkgroup_lists: Vec::new(),
            radio_ids: Vec::new(),
            extras: Extras::new(),
        }
    }
}

/// Item counts, for summaries.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counts {
    pub channels: usize,
    pub zones: usize,
    pub scan_lists: usize,
    pub talkgroups: usize,
    pub talkgroup_lists: usize,
    pub radio_ids: usize,
}

impl Codeplug {
    pub fn counts(&self) -> Counts {
        Counts {
            channels: self.channels.len(),
            zones: self.zones.len(),
            scan_lists: self.scan_lists.len(),
            talkgroups: self.talkgroups.len(),
            talkgroup_lists: self.talkgroup_lists.len(),
            radio_ids: self.radio_ids.len(),
        }
    }

    pub fn channel(&self, id: &Id) -> Option<&Channel> {
        self.channels.iter().find(|c| &c.id == id)
    }

    pub fn talkgroup(&self, id: &Id) -> Option<&Talkgroup> {
        self.talkgroups.iter().find(|t| &t.id == id)
    }

    /// Name lookup tables by kind, for resolving references by id in bulk.
    pub fn names(&self) -> NameIndex {
        let mut index = NameIndex::default();
        let mut add = |kind: ItemKind, id: &Id, name: &str| {
            index.0.insert((kind, id.clone()), name.to_string());
        };
        for c in &self.channels {
            add(ItemKind::Channel, &c.id, &c.name);
        }
        for z in &self.zones {
            add(ItemKind::Zone, &z.id, &z.name);
        }
        for s in &self.scan_lists {
            add(ItemKind::ScanList, &s.id, &s.name);
        }
        for t in &self.talkgroups {
            add(ItemKind::Talkgroup, &t.id, &t.name);
        }
        for l in &self.talkgroup_lists {
            add(ItemKind::TalkgroupList, &l.id, &l.name);
        }
        for r in &self.radio_ids {
            add(ItemKind::RadioId, &r.id, &r.name);
        }
        index
    }
}

/// Maps (kind, id) to the item's name.
#[derive(Debug, Default)]
pub struct NameIndex(HashMap<(ItemKind, Id), String>);

impl NameIndex {
    pub fn name(&self, kind: ItemKind, id: &Id) -> Option<&str> {
        self.0.get(&(kind, id.clone())).map(String::as_str)
    }

    pub fn contains(&self, kind: ItemKind, id: &Id) -> bool {
        self.0.contains_key(&(kind, id.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::values::CtcssTone;

    #[test]
    fn ids_from_names() {
        let mut ids = IdAllocator::new();
        assert_eq!(
            ids.allocate("Local 2m Simplex", "ch").as_str(),
            "local-2m-simplex"
        );
        assert_eq!(
            ids.allocate("local 2m simplex!", "ch").as_str(),
            "local-2m-simplex-2"
        );
        assert_eq!(ids.allocate("  ", "ch").as_str(), "ch");
        assert_eq!(ids.allocate("***", "ch").as_str(), "ch-2");
        assert_eq!(ids.allocate("Café Größe", "ch").as_str(), "cafe-grosse");
        assert!(!ids.reserve(&Id::new("ch")));
    }

    #[test]
    fn many_identical_names_allocate_quickly() {
        let mut ids = IdAllocator::new();
        for _ in 0..50_000 {
            ids.allocate("Same", "ch");
        }
        assert_eq!(ids.allocate("Same", "ch").as_str(), "same-50001");
        // A name that happens to look like a generated id is still made unique.
        assert_eq!(ids.allocate("same 50002", "ch").as_str(), "same-50002");
        assert_eq!(ids.allocate("Same", "ch").as_str(), "same-50003");
    }

    #[test]
    fn channel_json_shape() {
        let ch = Channel {
            id: Id::new("simplex"),
            name: "Simplex".into(),
            rx_frequency: Frequency::from_hz(146_520_000),
            tx_frequency: Frequency::from_hz(146_520_000),
            rx_only: false,
            power: Power::watts(5),
            tx_timeout: Timeout::Seconds(180),
            tx_permit: TxPermit::Always,
            scan: ChannelScan::default(),
            mode: Mode::Fm(FmSettings {
                bandwidth: FmSettings::WIDE,
                squelch: Squelch::Default,
                rx_tone: None,
                tx_tone: Some(Tone::Ctcss(CtcssTone::parse_hz("100.0").unwrap())),
            }),
            provenance: None,
            extras: Extras::new(),
        };
        let json = serde_json::to_value(&ch).unwrap();
        assert_eq!(json["mode"], "fm");
        assert_eq!(json["rx_frequency"], 146_520_000);
        assert_eq!(json["tx_tone"]["ctcss"], 100.0);
        assert_eq!(json["power"]["milliwatts"], 5000);
        let back: Channel = serde_json::from_value(json).unwrap();
        assert_eq!(back, ch);
    }
}
