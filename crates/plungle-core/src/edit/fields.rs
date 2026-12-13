//! The column schema: which fields each kind of item has, their types, and where they apply.
//!
//! The grid builds its columns and cell editors from this, so a new field appears in the editor
//! without front-end changes. Keys are stable (they appear in edits and view rows); labels use
//! the terms CPS programs use.

use serde::Serialize;

use crate::diagnostics::ItemKind;
use crate::model::ModeKind;

/// How a field's value is typed, parsed, shown, and sorted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldType {
    Text,
    /// MHz.
    Frequency,
    /// Signed MHz, TX minus RX; editing it sets TX.
    Offset,
    /// "" none, "100.0" CTCSS, "D023N" DCS.
    Tone,
    Power,
    Timeout,
    Squelch,
    Enum,
    Bool,
    Number,
    /// The id of another item, "" for none.
    Reference,
    /// Calculated from other items; read-only.
    Derived,
}

/// One choice of an enum field: the value used in edits and a label for people.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct EnumOption {
    pub value: &'static str,
    pub label: &'static str,
}

const fn opt(value: &'static str, label: &'static str) -> EnumOption {
    EnumOption { value, label }
}

// serde's `skip_serializing_if` passes a reference to the field, hence the `&&`.
fn no_options(options: &&[EnumOption]) -> bool {
    options.is_empty()
}

fn no_modes(modes: &&[ModeKind]) -> bool {
    modes.is_empty()
}

/// One column.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct FieldInfo {
    pub key: &'static str,
    pub label: &'static str,
    #[serde(rename = "type")]
    pub field_type: FieldType,
    pub editable: bool,
    pub help: &'static str,
    /// Choices (enum fields only).
    #[serde(skip_serializing_if = "no_options")]
    pub options: &'static [EnumOption],
    /// The kind referred to (reference fields only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference: Option<ItemKind>,
    /// Channel modes the field applies to; empty means all.
    #[serde(skip_serializing_if = "no_modes")]
    pub modes: &'static [ModeKind],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<u32>,
    /// Suggested column width in characters.
    pub width: u32,
}

impl FieldInfo {
    const fn new(
        key: &'static str,
        label: &'static str,
        field_type: FieldType,
        width: u32,
        help: &'static str,
    ) -> Self {
        FieldInfo {
            key,
            label,
            field_type,
            editable: true,
            help,
            options: &[],
            reference: None,
            modes: &[],
            min: None,
            max: None,
            width,
        }
    }

    const fn options(mut self, options: &'static [EnumOption]) -> Self {
        self.options = options;
        self
    }

    const fn refers_to(mut self, kind: ItemKind) -> Self {
        self.reference = Some(kind);
        self
    }

    const fn only_modes(mut self, modes: &'static [ModeKind]) -> Self {
        self.modes = modes;
        self
    }

    const fn range(mut self, min: u32, max: u32) -> Self {
        self.min = Some(min);
        self.max = Some(max);
        self
    }

    const fn read_only(mut self) -> Self {
        self.editable = false;
        self
    }

    /// Whether the field applies to a channel in `mode`.
    pub fn applies_to(&self, mode: ModeKind) -> bool {
        self.modes.is_empty() || self.modes.contains(&mode)
    }
}

const FM: &[ModeKind] = &[ModeKind::Fm];
const FM_AM: &[ModeKind] = &[ModeKind::Fm, ModeKind::Am];
const DMR: &[ModeKind] = &[ModeKind::Dmr];

const MODES: &[EnumOption] = &[opt("fm", "FM"), opt("am", "AM"), opt("dmr", "DMR")];
const BANDWIDTHS: &[EnumOption] = &[
    opt("12.5", "12.5 kHz"),
    opt("20", "20 kHz"),
    opt("25", "25 kHz"),
];
const TIMESLOTS: &[EnumOption] = &[opt("1", "Slot 1"), opt("2", "Slot 2")];
const PERMITS: &[EnumOption] = &[
    opt("always", "Always"),
    opt("channel_free", "Channel free"),
    opt("different_tone", "Different CTCSS/DCS"),
    opt("same_color_code", "Same color code"),
    opt("different_color_code", "Different color code"),
];
const CALL_TYPES: &[EnumOption] = &[
    opt("group", "Group"),
    opt("private", "Private"),
    opt("all_call", "All call"),
];

use FieldType as T;

static CHANNEL: [FieldInfo; 22] = [
    FieldInfo::new(
        "name",
        "Name",
        T::Text,
        18,
        "The channel's name as shown on the radio.",
    ),
    FieldInfo::new(
        "mode",
        "Mode",
        T::Enum,
        6,
        "FM, AM, or DMR. Changing it drops settings of the old mode.",
    )
    .options(MODES),
    FieldInfo::new(
        "rx_frequency",
        "RX MHz",
        T::Frequency,
        10,
        "Receive frequency in MHz, e.g. 146.520",
    ),
    FieldInfo::new(
        "tx_frequency",
        "TX MHz",
        T::Frequency,
        10,
        "Transmit frequency in MHz, e.g. 146.520",
    ),
    FieldInfo::new(
        "offset",
        "Offset",
        T::Offset,
        8,
        "Transmit minus receive in MHz, e.g. +0.6 or -5; setting it changes the transmit frequency.",
    ),
    FieldInfo::new(
        "power",
        "Power",
        T::Power,
        8,
        "\"default\" or watts, e.g. 5 or 500 mW.",
    ),
    FieldInfo::new(
        "bandwidth",
        "Bandwidth",
        T::Enum,
        10,
        "Channel bandwidth in kHz (FM only).",
    )
    .options(BANDWIDTHS)
    .only_modes(FM),
    FieldInfo::new(
        "squelch",
        "Squelch",
        T::Squelch,
        8,
        "\"default\" or 0-100 (FM and AM).",
    )
    .only_modes(FM_AM),
    FieldInfo::new(
        "rx_tone",
        "CTCSS/DCS RX",
        T::Tone,
        10,
        "Tone needed to open squelch: blank for none, 100.0 for CTCSS, D023N for DCS (FM only).",
    )
    .only_modes(FM),
    FieldInfo::new(
        "tx_tone",
        "CTCSS/DCS TX",
        T::Tone,
        10,
        "Tone sent while transmitting: blank for none, 100.0 for CTCSS, D023N for DCS (FM only).",
    )
    .only_modes(FM),
    FieldInfo::new("timeslot", "Timeslot", T::Enum, 8, "DMR timeslot, 1 or 2.")
        .options(TIMESLOTS)
        .only_modes(DMR),
    FieldInfo::new(
        "color_code",
        "Color code",
        T::Number,
        6,
        "DMR color code, 0-15.",
    )
    .range(0, 15)
    .only_modes(DMR),
    FieldInfo::new(
        "talkgroup",
        "Talkgroup",
        T::Reference,
        14,
        "The DMR talkgroup (contact) transmitted to.",
    )
    .refers_to(ItemKind::Talkgroup)
    .only_modes(DMR),
    FieldInfo::new(
        "talkgroup_list",
        "RX group list",
        T::Reference,
        14,
        "The DMR receive group list.",
    )
    .refers_to(ItemKind::TalkgroupList)
    .only_modes(DMR),
    FieldInfo::new(
        "radio_id",
        "Radio ID",
        T::Reference,
        12,
        "The radio ID used on this channel; blank for the radio's default.",
    )
    .refers_to(ItemKind::RadioId)
    .only_modes(DMR),
    FieldInfo::new(
        "rx_only",
        "RX only",
        T::Bool,
        6,
        "Receive only: the radio will not transmit on this channel.",
    ),
    FieldInfo::new(
        "tx_permit",
        "TX permit",
        T::Enum,
        14,
        "When the radio may transmit.",
    )
    .options(PERMITS),
    FieldInfo::new(
        "tx_timeout",
        "TX timeout",
        T::Timeout,
        8,
        "\"default\", \"off\", or seconds, e.g. 180.",
    ),
    FieldInfo::new(
        "scan_list",
        "Scan list",
        T::Reference,
        14,
        "The scan list used when scanning starts on this channel.",
    )
    .refers_to(ItemKind::ScanList),
    FieldInfo::new(
        "skip_zone",
        "Skip in zone scan",
        T::Bool,
        6,
        "Leave this channel out when scanning its zone.",
    ),
    FieldInfo::new(
        "skip_all",
        "Skip in all scan",
        T::Bool,
        6,
        "Leave this channel out when scanning all channels.",
    ),
    FieldInfo::new(
        "zones",
        "Zones",
        T::Derived,
        18,
        "The zones containing this channel.",
    )
    .read_only(),
];

static ZONE: [FieldInfo; 2] = [
    FieldInfo::new("name", "Name", T::Text, 18, "The zone's name."),
    FieldInfo::new(
        "members",
        "Channels",
        T::Derived,
        8,
        "Number of channels in the zone.",
    )
    .read_only(),
];

static SCAN_LIST: [FieldInfo; 3] = [
    FieldInfo::new("name", "Name", T::Text, 18, "The scan list's name."),
    FieldInfo::new(
        "members",
        "Channels",
        T::Derived,
        8,
        "Number of channels in the scan list.",
    )
    .read_only(),
    FieldInfo::new(
        "used_by",
        "Used by",
        T::Derived,
        8,
        "Number of channels using this scan list.",
    )
    .read_only(),
];

static TALKGROUP: [FieldInfo; 5] = [
    FieldInfo::new("name", "Name", T::Text, 18, "The talkgroup's name."),
    FieldInfo::new(
        "number",
        "Number",
        T::Number,
        10,
        "The DMR talkgroup or contact number, 1-16777215.",
    )
    .range(1, 16_777_215),
    FieldInfo::new(
        "call_type",
        "Call type",
        T::Enum,
        10,
        "Group call, private call, or all call.",
    )
    .options(CALL_TYPES),
    FieldInfo::new(
        "alert",
        "Alert",
        T::Bool,
        6,
        "Ring or alert on incoming calls.",
    ),
    FieldInfo::new(
        "used_by",
        "Used by",
        T::Derived,
        8,
        "Number of channels and receive group lists using this talkgroup.",
    )
    .read_only(),
];

static TALKGROUP_LIST: [FieldInfo; 3] = [
    FieldInfo::new(
        "name",
        "Name",
        T::Text,
        18,
        "The receive group list's name.",
    ),
    FieldInfo::new(
        "members",
        "Talkgroups",
        T::Derived,
        8,
        "Number of talkgroups in the list.",
    )
    .read_only(),
    FieldInfo::new(
        "used_by",
        "Used by",
        T::Derived,
        8,
        "Number of channels using this receive group list.",
    )
    .read_only(),
];

static RADIO_ID: [FieldInfo; 2] = [
    FieldInfo::new("name", "Name", T::Text, 18, "A name for this radio ID."),
    FieldInfo::new("number", "DMR ID", T::Number, 10, "The DMR ID, 1-16777215.")
        .range(1, 16_777_215),
];

/// The fields of `kind`, in column order. Bands have none (the editor never edits them).
pub(crate) fn field_infos(kind: ItemKind) -> &'static [FieldInfo] {
    match kind {
        ItemKind::Channel => &CHANNEL,
        ItemKind::Zone => &ZONE,
        ItemKind::ScanList => &SCAN_LIST,
        ItemKind::Talkgroup => &TALKGROUP,
        ItemKind::TalkgroupList => &TALKGROUP_LIST,
        ItemKind::RadioId => &RADIO_ID,
        ItemKind::Band => &[],
    }
}

/// The column schema for `kind`.
pub fn fields(kind: ItemKind) -> Vec<FieldInfo> {
    field_infos(kind).to_vec()
}

/// Looks up one field by key.
pub(crate) fn find_field(kind: ItemKind, key: &str) -> Option<&'static FieldInfo> {
    field_infos(kind).iter().find(|f| f.key == key)
}
