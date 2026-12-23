//! Driver for the Anytone CPS CSV export (`anytone_x78`).
//!
//! The Anytone CPS ("Export All") writes one quoted CSV file per table plus a `.LST` index. The
//! format, its vocabularies, and what is verified versus guessed are documented in
//! `docs/radios/anytone_x78.md`; read that first.
//!
//! The Alinco DJ-MD5T CPS is a near-identical format. Everything that differs between such CPSs
//! lives in a [`Dialect`] (file names, column sets, power names); only the Anytone dialect exists,
//! so adding Alinco later means adding a second `Dialect` constant and driver struct.
//!
//! How the pieces fit:
//!
//! * [`read`] turns the tables into model items. Files refer to each other by name (plus
//!   frequency or DMR ID), which is resolved to ids at the end.
//! * [`write`] first decides which items fit the radio and what their names will be, then renders
//!   each file. Everything plungle changes or leaves out is reported as a diagnostic.
//! * Columns and whole files plungle's model has no field for are kept in
//!   `extras["anytone_x78"]`, so a same-driver round trip reproduces the package. Per-item
//!   columns are stored only when they differ from the CPS default; other files (APRS, HotKey,
//!   OptionalSetting, ...) are kept verbatim in the codeplug's extras under their file name.
//! * [`vocab`] has the value spellings (power names, channel types, TX permit, tones).

pub mod rdt;
mod read;
mod vocab;
mod write;

use super::{Detection, Driver, DriverInfo, GenerateOptions, Limits, ParseOptions};
use crate::diagnostics::{Diagnostics, Fatal};
use crate::model::{Codeplug, Extras, ModeKind};
use crate::package::FileSet;
use crate::text::{self, LineEnding, TextEncoding};
use crate::values::Frequency;

/// The driver's id, also the key of its entries in `extras`.
pub const DRIVER_ID: &str = "anytone_x78";

/// Encoding assumed for input that is not UTF-8, and used for output. The fixtures are pure
/// ASCII, so what the CPS really writes is unknown (docs/radios/anytone_x78.md). The CPS is a
/// Windows program, so the Windows ANSI code page for Western names is the best guess.
const ENCODING: TextEncoding = TextEncoding::WINDOWS_1252;

/// Line ending of generated files. The fixtures have LF, but git normalized them (see
/// CONTINUITY.md, "Fixture line endings are not original"); the legacy driver wrote CRLF.
const LINE_ENDING: LineEnding = LineEnding::CrLf;

// Limits. Channel count, name length, zone and talkgroup counts come from the legacy driver and
// manufacturer specs; the list sizes marked "guess" are from memory of the D878UV spec and have
// not been checked (docs/radios/anytone_x78.md, "Limits").
const MAX_CHANNELS: usize = 4000;
const MAX_NAME: usize = 16;
const MAX_ZONES: usize = 250;
const MAX_CHANNELS_PER_ZONE: usize = 250;
const MAX_SCAN_LISTS: usize = 250; // guess
const MAX_CHANNELS_PER_SCAN_LIST: usize = 50; // legacy
const MAX_TALKGROUPS: usize = 10_000;
const MAX_RX_GROUPS: usize = 250; // guess
const MAX_TALKGROUPS_PER_RX_GROUP: usize = 64; // guess
const MAX_RADIO_IDS: usize = 250; // guess

/// Channel numbers above this are the VFO A/B entries (4001, 4002), not channels.
const MAX_CHANNEL_NUMBER: u64 = 4000;

/// Frequency ranges: the AT-D878UV's VHF 136-174 and UHF 400-480 MHz (the CPS's own settings file
/// says 400-520 for UHF; the published specification is used here), plus 220-225 MHz, because the
/// real RMHAM sample export contains a 1.25 m channel. The 220 MHz range is UNVERIFIED (which
/// radio models take it, and whether the CPS accepts it on import, is unknown).
const FREQUENCY_RANGES: [(Frequency, Frequency); 3] = [
    (Frequency::from_mhz(136), Frequency::from_mhz(174)),
    (Frequency::from_mhz(220), Frequency::from_mhz(225)),
    (Frequency::from_mhz(400), Frequency::from_mhz(480)),
];

/// Everything that differs between CPSs of the Anytone family.
struct Dialect {
    /// Key of this driver's entries in `extras`.
    driver_id: &'static str,
    /// Power names with their nominal output in milliwatts, lowest first.
    power_levels: &'static [(&'static str, u32)],
    channel_file: &'static str,
    radio_ids_file: &'static str,
    zone_file: &'static str,
    scan_list_file: &'static str,
    rx_group_file: &'static str,
    /// Talkgroup file names; the first is written unless the source used another.
    talkgroups_files: [&'static str; 2],
    /// Extension of the index file.
    list_extension: &'static str,
    /// Name of the index file when the source had none.
    default_list_name: &'static str,
    channel_columns: &'static [&'static str],
    zone_columns: &'static [&'static str],
    scan_list_columns: &'static [&'static str],
    talkgroup_columns: &'static [&'static str],
    rx_group_columns: &'static [&'static str],
    radio_id_columns: &'static [&'static str],
    /// Defaults of the channel columns plungle has no model field for.
    channel_defaults: &'static [ColumnDefault],
    /// A column whose presence marks the newer channel layout (D578UV CPS), whose defaults differ
    /// in `newer_defaults`.
    newer_marker: &'static str,
    newer_defaults: &'static [ColumnDefault],
    scan_list_defaults: &'static [(&'static str, &'static str)],
    /// Order of files in the index (files not listed come last).
    file_order: &'static [&'static str],
}

/// What a channel column holds by default on an analog and on a digital row. `None`: the column
/// is part of the model for that row type, so it is not an extra there.
struct ColumnDefault {
    column: &'static str,
    analog: Option<&'static str>,
    digital: Option<&'static str>,
}

const fn both(column: &'static str, value: &'static str) -> ColumnDefault {
    ColumnDefault {
        column,
        analog: Some(value),
        digital: Some(value),
    }
}

const ANYTONE: Dialect = Dialect {
    driver_id: DRIVER_ID,
    power_levels: &[
        ("Low", 1000),
        ("Mid", 2500),
        ("High", 5000),
        ("Turbo", 7000),
    ],
    channel_file: "Channel.CSV",
    radio_ids_file: "RadioIDList.CSV",
    zone_file: "Zone.CSV",
    scan_list_file: "ScanList.CSV",
    rx_group_file: "ReceiveGroupCallList.CSV",
    talkgroups_files: ["TalkGroups.CSV", "ContactTalkGroups.CSV"],
    list_extension: ".LST",
    default_list_name: "plungle.LST",
    channel_columns: &[
        "No.",
        "Channel Name",
        "Receive Frequency",
        "Transmit Frequency",
        "Channel Type",
        "Transmit Power",
        "Band Width",
        "CTCSS/DCS Decode",
        "CTCSS/DCS Encode",
        "Contact",
        "Contact Call Type",
        "Contact TG/DMR ID",
        "Radio ID",
        "Busy Lock/TX Permit",
        "Squelch Mode",
        "Optional Signal",
        "DTMF ID",
        "2Tone ID",
        "5Tone ID",
        "PTT ID",
        "Color Code",
        "Slot",
        "Scan List",
        "Receive Group List",
        "PTT Prohibit",
        "Reverse",
        "Simplex TDMA",
        "Slot Suit",
        "AES Digital Encryption",
        "Digital Encryption",
        "Call Confirmation",
        "Talk Around(Simplex)",
        "Work Alone",
        "Custom CTCSS",
        "2TONE Decode",
        "Ranging",
        "Through Mode",
        "APRS RX",
        "Analog APRS PTT Mode",
        "Digital APRS PTT Mode",
        "APRS Report Type",
        "Digital APRS Report Channel",
        "Correct Frequency[Hz]",
        "SMS Confirmation",
        "Exclude channel from roaming",
        "DMR MODE",
        "DataACK Disable",
        "R5toneBot",
        "R5ToneEot",
        "Auto Scan",
        "Ana Aprs Mute",
        "Send Talker Alias",
        "AnaAprsTxPath",
        "ARC4",
        "ex_emg_kind",
    ],
    // "Zone Hide " really has a trailing space in the CPS header.
    zone_columns: &[
        "No.",
        "Zone Name",
        "Zone Channel Member",
        "Zone Channel Member RX Frequency",
        "Zone Channel Member TX Frequency",
        "A Channel",
        "A Channel RX Frequency",
        "A Channel TX Frequency",
        "B Channel",
        "B Channel RX Frequency",
        "B Channel TX Frequency",
        "Zone Hide ",
    ],
    scan_list_columns: &[
        "No.",
        "Scan List Name",
        "Scan Channel Member",
        "Scan Channel Member RX Frequency",
        "Scan Channel Member TX Frequency",
        "Scan Mode",
        "Priority Channel Select",
        "Priority Channel 1",
        "Priority Channel 1 RX Frequency",
        "Priority Channel 1 TX Frequency",
        "Priority Channel 2",
        "Priority Channel 2 RX Frequency",
        "Priority Channel 2 TX Frequency",
        "Revert Channel",
        "Look Back Time A[s]",
        "Look Back Time B[s]",
        "Dropout Delay Time[s]",
        "Dwell Time[s]",
    ],
    talkgroup_columns: &["No.", "Radio ID", "Name", "Call Type", "Call Alert"],
    rx_group_columns: &["No.", "Group Name", "Contact", "Contact TG/DMR ID"],
    radio_id_columns: &["No.", "Radio ID", "Name"],
    channel_defaults: &[
        ColumnDefault {
            column: "Band Width",
            analog: None,
            digital: Some("12.5K"),
        },
        ColumnDefault {
            column: "CTCSS/DCS Decode",
            analog: None,
            digital: Some("Off"),
        },
        ColumnDefault {
            column: "CTCSS/DCS Encode",
            analog: None,
            digital: Some("Off"),
        },
        ColumnDefault {
            column: "Squelch Mode",
            analog: None,
            digital: Some("Carrier"),
        },
        ColumnDefault {
            column: "Color Code",
            analog: Some("1"),
            digital: None,
        },
        ColumnDefault {
            column: "Slot",
            analog: Some("1"),
            digital: None,
        },
        ColumnDefault {
            column: "Receive Group List",
            analog: Some("None"),
            digital: None,
        },
        both("Optional Signal", "Off"),
        both("DTMF ID", "1"),
        both("2Tone ID", "1"),
        both("5Tone ID", "1"),
        both("PTT ID", "Off"),
        both("Reverse", "Off"),
        both("Simplex TDMA", "Off"),
        both("Slot Suit", "Off"),
        both("TDMA", "Off"),
        both("TDMA Adaptive", "Off"),
        both("AES Digital Encryption", "Normal Encryption"),
        both("Digital Encryption", "Off"),
        both("Call Confirmation", "Off"),
        both("Talk Around(Simplex)", "Off"),
        both("Work Alone", "Off"),
        both("Custom CTCSS", "251.1"),
        both("2TONE Decode", "0"),
        both("Ranging", "Off"),
        both("Through Mode", "Off"),
        both("Simplex", "Off"),
        both("APRS RX", "Off"),
        both("Analog APRS PTT Mode", "Off"),
        both("Digital APRS PTT Mode", "Off"),
        both("APRS Report Type", "Off"),
        both("Digital APRS Report Channel", "1"),
        both("Correct Frequency[Hz]", "0"),
        both("SMS Confirmation", "Off"),
        both("Exclude channel from roaming", "0"),
        ColumnDefault {
            column: "DMR MODE",
            analog: Some("0"),
            digital: Some("1"),
        },
        both("DataACK Disable", "0"),
        both("R5toneBot", "0"),
        both("R5ToneEot", "0"),
        both("Auto Scan", "0"),
        both("Ana Aprs Mute", "0"),
        both("Send Talker Alias", "0"),
        both("AnaAprsTxPath", "0"),
        both("ARC4", "0"),
        both("ex_emg_kind", "0"),
    ],
    newer_marker: "TDMA Adaptive",
    newer_defaults: &[
        ColumnDefault {
            column: "Color Code",
            analog: Some("0"),
            digital: None,
        },
        both("Custom CTCSS", "0.0"),
        ColumnDefault {
            column: "DMR MODE",
            analog: Some("1"),
            digital: Some("1"),
        },
    ],
    scan_list_defaults: &[
        ("Scan Mode", "Off"),
        ("Priority Channel Select", "Off"),
        ("Priority Channel 1", "Off"),
        ("Priority Channel 1 RX Frequency", ""),
        ("Priority Channel 1 TX Frequency", ""),
        ("Priority Channel 2", "Off"),
        ("Priority Channel 2 RX Frequency", ""),
        ("Priority Channel 2 TX Frequency", ""),
        ("Revert Channel", "Selected"),
        ("Look Back Time A[s]", "2.0"),
        ("Look Back Time B[s]", "3.0"),
        ("Dropout Delay Time[s]", "3.1"),
        ("Dwell Time[s]", "3.1"),
    ],
    file_order: &[
        "Channel.CSV",
        "RadioIDList.CSV",
        "Zone.CSV",
        "ScanList.CSV",
        "AnalogAddressBook.CSV",
        "TalkGroups.CSV",
        "ContactTalkGroups.CSV",
        "PrefabricatedSMS.CSV",
        "FM.CSV",
        "ReceiveGroupCallList.CSV",
        "5ToneEncode.CSV",
        "2ToneEncode.CSV",
        "DTMFEncode.CSV",
        "HotKey_QuickCall.CSV",
        "HotKey_State.CSV",
        "HotKey_HotKey.CSV",
        "DigitalContactList.CSV",
        "AutoRepeaterOffsetFrequencys.CSV",
        "RoamingChannel.CSV",
        "RoamingZone.CSV",
        "APRS.CSV",
        "AMAir.CSV",
        "GPSRoaming.CSV",
        "OptionalSetting.CSV",
        "AlertTone.CSV",
        "AESEncryptionCode.CSV",
        "ARC4EncryptionCode.CSV",
    ],
};

/// The outcome of looking up a channel column's default for one row type.
enum ColumnKind<'a> {
    /// plungle does not know the column.
    Unknown,
    /// The model covers this column on this kind of row.
    Modeled,
    /// An extra, with the value the CPS writes by default.
    Default(&'a str),
}

impl Dialect {
    /// Whether a channel header uses the newer layout (see [`Dialect::newer_marker`]).
    fn is_newer_layout(&self, header: &[String]) -> bool {
        header
            .iter()
            .any(|h| crate::drivers::csv_util::same_name(h, self.newer_marker))
    }

    fn channel_column(&self, newer: bool, column: &str, digital: bool) -> ColumnKind<'_> {
        let tables: &[&[ColumnDefault]] = if newer {
            &[self.newer_defaults, self.channel_defaults]
        } else {
            &[self.channel_defaults]
        };
        for table in tables {
            if let Some(found) = table
                .iter()
                .find(|c| crate::drivers::csv_util::same_name(c.column, column))
            {
                let value = if digital { found.digital } else { found.analog };
                return match value {
                    Some(v) => ColumnKind::Default(v),
                    None => ColumnKind::Modeled,
                };
            }
        }
        ColumnKind::Unknown
    }

    /// Whether `column` is one the channel reader/writer knows about (modeled or with a default).
    fn knows_channel_column(&self, column: &str) -> bool {
        const MODELED: [&str; 14] = [
            "No.",
            "Channel Name",
            "Receive Frequency",
            "Transmit Frequency",
            "Channel Type",
            "Transmit Power",
            "Contact",
            "Contact Call Type",
            "Contact TG/DMR ID",
            "Radio ID",
            "Busy Lock/TX Permit",
            "Scan List",
            "PTT Prohibit",
            "TX Prohibit",
        ];
        MODELED
            .iter()
            .any(|m| crate::drivers::csv_util::same_name(m, column))
            || self
                .channel_defaults
                .iter()
                .chain(self.newer_defaults)
                .any(|c| crate::drivers::csv_util::same_name(c.column, column))
    }

    fn knows_column(columns: &[&str], column: &str) -> bool {
        columns
            .iter()
            .any(|c| crate::drivers::csv_util::same_name(c, column))
    }
}

/// The Anytone CPS driver. Stateless; see [`INFO`] for what it declares.
pub struct AnytoneX78;

static INFO: DriverInfo = DriverInfo {
    id: DRIVER_ID,
    name: "Anytone CPS",
    radios: &[
        "Anytone AT-D878UV",
        "Anytone AT-D878UV II (untested)",
        "Anytone AT-D868UV (untested)",
        "Anytone AT-D578UV (layout supported, power levels unverified)",
    ],
    cps: "Anytone D878UV CPS 3.04 (CSV layout); D578UV CPS export also read",
    can_parse: true,
    can_generate: true,
    limits: Limits {
        modes: &[ModeKind::Fm, ModeKind::Dmr],
        frequency_ranges: &FREQUENCY_RANGES,
        channels: Some(MAX_CHANNELS),
        channel_name_len: Some(MAX_NAME),
        zones: Some(MAX_ZONES),
        zone_name_len: Some(MAX_NAME),
        channels_per_zone: Some(MAX_CHANNELS_PER_ZONE),
        scan_lists: Some(MAX_SCAN_LISTS),
        scan_list_name_len: Some(MAX_NAME),
        channels_per_scan_list: Some(MAX_CHANNELS_PER_SCAN_LIST),
        talkgroups: Some(MAX_TALKGROUPS),
        talkgroup_name_len: Some(MAX_NAME),
        talkgroup_lists: Some(MAX_RX_GROUPS),
        talkgroup_list_name_len: Some(MAX_NAME),
        talkgroups_per_list: Some(MAX_TALKGROUPS_PER_RX_GROUP),
        radio_ids: Some(MAX_RADIO_IDS),
        radio_id_name_len: Some(MAX_NAME),
    },
    default_encoding: ENCODING,
    files: &[
        "Channel.CSV",
        "RadioIDList.CSV",
        "Zone.CSV",
        "ScanList.CSV",
        "TalkGroups.CSV",
        "ReceiveGroupCallList.CSV",
    ],
    export_instructions: "1. Open your codeplug in the Anytone CPS.\n\
        2. Choose **Tool > Export > Export All (Default CSV FileName)** and pick an **empty folder**.\n\
        3. Give plungle that folder: all the `.CSV` files and the `.LST` file (at least `Channel.CSV`; \
        `Zone.CSV`, `ScanList.CSV`, `TalkGroups.CSV`, `ReceiveGroupCallList.CSV` and `RadioIDList.CSV` are also converted).",
    import_instructions: "1. Put the generated files in one folder; keep their names.\n\
        2. Close any program that has them open (a spreadsheet locks them).\n\
        3. In the Anytone CPS choose **Tool > Import** and select the `.LST` file \
        (menu wording unverified; the `.LST` names the CSV files to read).\n\
        4. Check the result and save under a new name before writing it to the radio.",
};

impl Driver for AnytoneX78 {
    fn info(&self) -> &DriverInfo {
        &INFO
    }

    fn detect(&self, files: &FileSet) -> Detection {
        read::detect(&ANYTONE, files)
    }

    fn parse(
        &self,
        files: &FileSet,
        options: &ParseOptions,
        diags: &mut Diagnostics,
    ) -> Result<Codeplug, Fatal> {
        read::parse_package(&ANYTONE, files, options, diags)
    }

    fn generate(
        &self,
        codeplug: &Codeplug,
        _options: &GenerateOptions,
        diags: &mut Diagnostics,
    ) -> Result<FileSet, Fatal> {
        Ok(write::generate_package(&ANYTONE, codeplug, diags))
    }
}

// --- helpers shared by reading and writing -------------------------------------------------------

/// One CSV line the way the Anytone CPS writes it: every field quoted, quotes doubled.
fn quote_all(fields: &[String]) -> String {
    let quoted: Vec<String> = fields
        .iter()
        .map(|f| format!("\"{}\"", f.replace('"', "\"\"")))
        .collect();
    quoted.join(",")
}

/// The directory part of a package path ("" for a file at the top level).
fn directory_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

fn join_path(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else {
        format!("{dir}/{name}")
    }
}

/// Wraps this driver's extras in the model's `driver id -> (field -> value)` shape.
fn own_extras(values: std::collections::BTreeMap<String, String>) -> Extras {
    let mut extras = Extras::new();
    if !values.is_empty() {
        extras.insert(DRIVER_ID.to_string(), values);
    }
    extras
}

/// One of this driver's extras of an item.
fn extra<'a>(extras: &'a Extras, key: &str) -> Option<&'a str> {
    extras.get(DRIVER_ID)?.get(key).map(String::as_str)
}

/// Extras key for the raw header line of a file whose header is not the usual one.
fn header_key(file: &str) -> String {
    format!("{file} header")
}

/// Extras key of the name of the `.LST` index file.
const LIST_FILE_KEY: &str = "list file";
/// Extras key of the talkgroup file's name when it is not the default one.
const TALKGROUPS_FILE_KEY: &str = "talkgroups file";
/// Extras key of the raw VFO A/B rows of the channel file.
const VFO_ROWS_KEY: &str = "vfo rows";

/// Text for a file kept verbatim: LF line endings, as stored in the codeplug's extras.
fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Encodes `text` (LF line ends) as an output file: CRLF, the driver's encoding.
fn render_text(file: &str, text: &str, diags: &mut Diagnostics) -> Vec<u8> {
    let with_eol = text.replace('\n', LINE_ENDING.as_str());
    let output = text::OutputEncoding {
        encoding: ENCODING,
        bom: false,
    };
    text::encode(file, &with_eol, output, diags)
}
