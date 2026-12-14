//! Driver for the Ailunce HD1 / HD1(GPS) CPS CSV export (`ailunce_hd1`).
//!
//! The CPS exports only `Channels.csv`, `Contacts.csv` and `PriorityContacts.csv`; there are no
//! zones, scan lists, radio IDs or talkgroup list files. The fixture is the source of truth for
//! the format (`fixtures/ailunce_hd1/basic`, CPS v3.03). What is verified versus guessed is
//! listed in `docs/radios/ailunce_hd1.md`.
//!
//! How the files map to the model:
//!
//! * `PriorityContacts.csv` rows are the talkgroups (All Call / Private Call / Group Call).
//! * `Channels.csv` rows 1-2 are the VFOs, then 3000 rows of which unused ones are empty. A
//!   channel's `Contacts` cell and its `Group Lists 1..33` cells refer to priority contacts by
//!   alias (`Priority Contacts: <alias>`). The group lists have no names and live in the channel
//!   row, so reading creates one talkgroup list ("Rx List 1", ...) per distinct set of members,
//!   and writing flattens a channel's list back into its row.
//! * `Contacts.csv` is the radio's address book (name, city, ...), which the model has no place
//!   for. Its rows (and the VFO rows) are kept verbatim in the codeplug extras.
//! * Columns without a model field are kept in `extras["ailunce_hd1"]`, only when they differ
//!   from the CPS default, so a same-driver round trip is exact.

use std::collections::{BTreeMap, HashMap};

use super::csv_util::{self, Record, Table};
use super::{Detection, Driver, DriverInfo, GenerateOptions, Limits, ParseOptions};
use crate::diagnostics::{Code, Diagnostic, Diagnostics, Fatal, ItemKind, Severity};
use crate::model::{
    CallType, Channel, ChannelScan, Codeplug, DmrSettings, Extras, FmSettings, Id, IdAllocator,
    Mode, ModeKind, Provenance, Talkgroup, TalkgroupList, TxPermit,
};
use crate::package::FileSet;
use crate::text::{self, LineEnding, OutputEncoding, TextEncoding};
use crate::values::{
    ColorCode, CtcssTone, DcsCode, DmrNumber, Frequency, Power, Squelch, Timeout, Timeslot, Tone,
};

/// The driver's id, also the key of its entries in `extras`.
pub const DRIVER_ID: &str = "ailunce_hd1";

/// The fixture is pure ASCII, so the CPS's real encoding is unknown (the same situation as
/// OpenGD77); Windows-1252 is what a Windows program writes for Western names.
const ENCODING: TextEncoding = TextEncoding::WINDOWS_1252;

/// The fixture has LF, but git normalized it (CONTINUITY.md, "Fixture line endings are not
/// original"). The CPS is a Windows program and the other drivers write CRLF; change this one
/// constant if a fresh export proves otherwise.
const LINE_ENDING: LineEnding = LineEnding::CrLf;

const CHANNELS_CSV: &str = "Channels.csv";
const CONTACTS_CSV: &str = "Contacts.csv";
const PRIORITY_CSV: &str = "PriorityContacts.csv";

/// Rows in Channels.csv after the two VFO rows; unused ones are exported empty.
const MAX_CHANNELS: usize = 3000;
/// Longest name in the fixture ("VHF RX Only---"); the legacy driver also used 14. Applied to
/// contact aliases as well, which is an assumption.
const MAX_NAME: usize = 14;
/// `Group Lists 1..33` columns.
const MAX_GROUP_MEMBERS: usize = 33;

const TOT_STEP: u32 = 15;
const TOT_MAX: u32 = 600;
/// Written when the codeplug has no timeout setting (legacy driver notes: CPS default 75S).
const TOT_DEFAULT: &str = "75S";
const TOT_ENDLESS: &str = "Endless";

// Channels.csv columns used by name. "Tx Authority" occurs twice: the first is the general TX
// permission, the second the DMR admit criterion (Always / Color Code / Channel free).
const CH_NUMBER: &str = "No.";
const CH_TYPE: &str = "Channel Type";
const CH_NAME: &str = "Channel Alias";
const CH_RX: &str = "Rx Frequency";
const CH_TX: &str = "Tx Frequency";
const CH_POWER: &str = "Tx Power";
const CH_TOT: &str = "TOT";
const CH_SCAN: &str = "Scan Add/Step";
const CH_BANDWIDTH: &str = "Band Width";
const CH_RX_TONE: &str = "Dec QT/DQT";
const CH_TX_TONE: &str = "Enc QT/DQT";
const CH_AUTHORITY: &str = "Tx Authority";
const CH_SLOT: &str = "Slot";
const CH_COLOR: &str = "Color Code";
const CH_CONTACTS: &str = "Contacts";
const CH_GROUP_LIST: &str = "Group Lists";
/// Extras key for the second "Tx Authority" of an analog row (meaningless there, but kept).
const EXTRA_ADMIT: &str = "Tx Authority (DMR)";

const ANALOG: &str = "Analog CH";
const DIGITAL: &str = "Digital CH";
const CONTACT_PREFIX: &str = "Priority Contacts:";

/// The header of Channels.csv: the columns before and after the 33 `Group Lists N` columns, and
/// the empty column the CPS puts behind the trailing delimiter.
const HEADER_BEFORE_LISTS: [&str; 30] = [
    "No.",
    "Channel Type",
    "Channel Alias",
    "Rx Frequency",
    "Tx Frequency",
    "Tx Power",
    "TOT",
    "VOX",
    "VOX Level",
    "Scan Add/Step",
    "Channel Work Alone",
    "Default to Talkaround",
    "Band Width",
    "Dec QT/DQT",
    "Enc QT/DQT",
    "Tx Authority",
    "Relay",
    "Work Mode",
    "Slot",
    "ID Setting",
    "Color Code",
    "Encryption",
    "Encryption Type",
    "Encryption Key",
    "Promiscuous",
    "Tx Authority",
    "Kill Code",
    "WakeUp Code",
    "Contacts",
    "Rx Group Lists",
];
const HEADER_AFTER_LISTS: [&str; 6] = [
    "GPS",
    "Send GPS Info",
    "Receive GPS Info",
    "GPS Timing Report",
    "GPS Timing Report TX Contacts",
    "",
];

/// Columns without a model field: (name, default on analog rows, default on digital rows). `None`
/// means the model holds that column for that kind of row (so it is no extra). Defaults are what
/// the fixture's rows have.
const EXTRA_COLUMNS: [(&str, Option<&str>, Option<&str>); 24] = [
    ("VOX", Some("No"), Some("No")),
    ("VOX Level", Some("1"), Some("1")),
    ("Channel Work Alone", Some("No"), Some("No")),
    ("Default to Talkaround", Some("No"), Some("No")),
    ("Relay", Some("No"), Some("No")),
    ("Work Mode", Some("Simplex"), Some("Repeat")),
    ("ID Setting", Some("radio-1"), Some("radio-1")),
    ("Encryption", Some("No"), Some("No")),
    ("Encryption Type", Some("Normal Mode"), Some("Normal Mode")),
    ("Encryption Key", Some("1"), Some("1")),
    ("Promiscuous", Some("No"), Some("No")),
    ("Kill Code", Some("None"), Some("None")),
    ("WakeUp Code", Some("None"), Some("None")),
    ("Rx Group Lists", Some("Custom"), Some("Custom")),
    ("GPS", Some("No"), Some("No")),
    ("Send GPS Info", Some("No"), Some("No")),
    ("Receive GPS Info", Some("No"), Some("No")),
    ("GPS Timing Report", Some("OFF"), Some("OFF")),
    (
        "GPS Timing Report TX Contacts",
        Some("TX Contact"),
        Some("TX Contact"),
    ),
    // Analog rows carry (unused) DMR settings, digital rows carry (unused) analog ones.
    (CH_SLOT, Some("Slot1"), None),
    (CH_COLOR, Some("1"), None),
    (CH_BANDWIDTH, None, Some("25K")),
    (CH_RX_TONE, None, Some("None")),
    (CH_TX_TONE, None, Some("None")),
];

// Priority contacts.
const PRIORITY_HEADER: [&str; 7] = [
    "No.",
    "Call Type",
    "Contacts Alias",
    "City",
    "Province",
    "Country",
    "Call ID",
];
const CONTACTS_HEADER: [&str; 6] = [
    "Call Type",
    "Contacts Alias",
    "City",
    "Province",
    "Country",
    "Call ID",
];
const PC_TYPE: &str = "Call Type";
const PC_NAME: &str = "Contacts Alias";
const PC_ID: &str = "Call ID";
/// Address columns of a priority contact, kept as extras when not empty.
const PC_ADDRESS: [&str; 3] = ["City", "Province", "Country"];

/// The VFO rows as the CPS writes them by default (fixture rows 1-2), used when a codeplug that
/// was not read from an HD1 export is written.
const VFO_ROWS: [(&str, &str); 2] = [
    (
        "VFO-A",
        "VFO-A,Digital CH,,145.32500,145.32500,High,180S,No,2,12.5K,No,No,12.5K,None,None,Allow TX,No,Simplex,Slot1,radio-1,0,No,Normal Mode,1,No,Always,None,None,Priority Contacts: ALLCALL,Custom,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,No,No,No,OFF,TX Contact,",
    ),
    (
        "VFO-B",
        "VFO-B,Digital CH,,410.32500,410.32500,High,180S,No,2,2.5K,No,No,12.5K,None,None,Allow TX,No,Simplex,Slot1,radio-2,0,No,Normal Mode,1,No,Always,None,None,None,Custom,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,No,Yes,No,80,TX Contact,",
    ),
];

/// HD1 power levels (CPS words) with the wattage the legacy notes give: VHF 10/5/1 W and UHF
/// 8/4/1 W. Unverified; used only to place an explicit wattage from another radio.
const POWER_LEVELS: [&str; 3] = ["Low", "Mid", "High"];
const VHF_MW: [u32; 3] = [1000, 5000, 10_000];
const UHF_MW: [u32; 3] = [1000, 4000, 8000];
/// At or below this the transmit frequency counts as VHF when choosing a wattage table.
const VHF_MAX: Frequency = Frequency::from_mhz(174);

/// The Ailunce HD1 driver. Stateless; see [`INFO`] for what it declares.
pub struct AilunceHd1;

static INFO: DriverInfo = DriverInfo {
    id: DRIVER_ID,
    name: "Ailunce HD1 CPS",
    radios: &["Ailunce HD1", "Ailunce HD1(GPS)"],
    cps: "Ailunce HD1(GPS) CPS v3.03",
    can_parse: true,
    can_generate: true,
    limits: Limits {
        modes: &[ModeKind::Fm, ModeKind::Dmr],
        // The fixture only shows 145-462 MHz and no source for the radio's coverage was found.
        frequency_ranges: &[],
        channels: Some(MAX_CHANNELS),
        channel_name_len: Some(MAX_NAME),
        // The CSV has no zones, scan lists or radio IDs; `generate` reports what it leaves out
        // (as information) rather than validation failing on every codeplug that has them.
        zones: None,
        zone_name_len: None,
        channels_per_zone: None,
        scan_lists: None,
        scan_list_name_len: None,
        channels_per_scan_list: None,
        talkgroups: None,
        talkgroup_name_len: Some(MAX_NAME),
        // Lists are per channel, so there is no limit on their number.
        talkgroup_lists: None,
        talkgroup_list_name_len: None,
        talkgroups_per_list: Some(MAX_GROUP_MEMBERS),
        radio_ids: None,
        radio_id_name_len: None,
    },
    default_encoding: ENCODING,
    files: &[CHANNELS_CSV, CONTACTS_CSV, PRIORITY_CSV],
    export_instructions: "1. Open your codeplug in the Ailunce HD1 CPS.\n\
        2. Export the channels, contacts, and priority contacts to CSV files (the CPS's \
        import/export menu), all into one **empty folder**.\n\
        3. Give plungle that folder (or the three files: `Channels.csv`, `Contacts.csv`, \
        `PriorityContacts.csv`).",
    import_instructions: "1. Put the generated CSV files in one folder; keep their names.\n\
        2. Close any program that has them open (a spreadsheet locks them).\n\
        3. In the Ailunce HD1 CPS import the channels, contacts, and priority contacts from \
        those files.\n\
        4. Set your DMR IDs and create zones and scan lists in the CPS (the CSV files cannot \
        carry them), check the result, and save under a new name before writing it to the radio.",
};

impl Driver for AilunceHd1 {
    fn info(&self) -> &DriverInfo {
        &INFO
    }

    fn detect(&self, files: &FileSet) -> Detection {
        let Some(file) = channels_file(files) else {
            return Detection::No;
        };
        let mut scratch = Diagnostics::new();
        if let Ok(decoded) = text::decode(&file.path, &file.bytes, ENCODING, None, &mut scratch) {
            let header = decoded.text.lines().next().unwrap_or("").to_lowercase();
            // OpenGD77's Channels.csv has "Channel Name"/"Channel Number" instead.
            if header.contains("channel alias") && header.contains("tx authority") {
                return Detection::Certain;
            }
            if header.contains("channel alias") {
                return Detection::Possible;
            }
        }
        let dir = directory_of(&file.path);
        if files.get(&join_path(dir, PRIORITY_CSV)).is_some() {
            Detection::Likely
        } else {
            Detection::No
        }
    }

    fn parse(
        &self,
        files: &FileSet,
        options: &ParseOptions,
        diags: &mut Diagnostics,
    ) -> Result<Codeplug, Fatal> {
        parse_package(files, options, diags)
    }

    fn generate(
        &self,
        codeplug: &Codeplug,
        _options: &GenerateOptions,
        diags: &mut Diagnostics,
    ) -> Result<FileSet, Fatal> {
        Ok(generate_package(codeplug, diags))
    }
}

// =============================================================================================
// Package helpers
// =============================================================================================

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

/// The `Channels.csv` with the shortest path (any folder, any capitalization).
fn channels_file(files: &FileSet) -> Option<&crate::package::File> {
    files
        .iter()
        .filter(|f| f.name().eq_ignore_ascii_case(CHANNELS_CSV))
        .min_by_key(|f| (f.path.len(), f.path.clone()))
}

/// Reads one file of the package into a table. `Ok(None)`: absent or without a header (reported).
/// `Err`: not text at all.
fn load_table(
    files: &FileSet,
    dir: &str,
    name: &str,
    options: &ParseOptions,
    diags: &mut Diagnostics,
) -> Result<Option<Table>, Fatal> {
    let Some(file) = files.get(&join_path(dir, name)) else {
        return Ok(None);
    };
    let decoded = text::decode(&file.path, &file.bytes, ENCODING, options.encoding, diags)?;
    Ok(csv_util::read_table(&file.path, &decoded.text, diags))
}

/// Like [`load_table`] for files the conversion can do without: absence is reported at
/// `missing_severity` and an undecodable file is an error diagnostic instead of a failure.
fn load_optional(
    files: &FileSet,
    dir: &str,
    name: &str,
    missing_severity: Severity,
    options: &ParseOptions,
    diags: &mut Diagnostics,
) -> Option<Table> {
    if files.get(&join_path(dir, name)).is_none() {
        let consequence = if name == PRIORITY_CSV {
            "there are no talkgroups, so channels cannot refer to contacts"
        } else {
            "it only holds the address book, which is not converted"
        };
        diags.push(csv_util::with_severity(
            Diagnostic::new(
                Code::MissingFile,
                format!("{name} was not found; {consequence}"),
            )
            .file(name)
            .help(
                "The Ailunce HD1 CPS exports three CSV files; include all of them when giving \
                 plungle the export.",
            ),
            missing_severity,
        ));
        return None;
    }
    match load_table(files, dir, name, options, diags) {
        Ok(table) => table,
        Err(Fatal(d)) => {
            diags.push(*d);
            None
        }
    }
}

fn missing_channels_file(files: &FileSet) -> Diagnostic {
    let found: Vec<&str> = files.iter().map(|f| f.path.as_str()).take(8).collect();
    let found = if found.is_empty() {
        "no files".to_string()
    } else {
        found.join(", ")
    };
    Diagnostic::new(
        Code::MissingFile,
        format!("{CHANNELS_CSV} was not found in the files you gave plungle (found: {found})"),
    )
    .file(CHANNELS_CSV)
    .help(
        "Export the channels, contacts, and priority contacts from the Ailunce HD1 CPS and give \
         plungle that whole folder (or zip): Channels.csv, Contacts.csv and PriorityContacts.csv. \
         File names must not be changed.",
    )
}

// =============================================================================================
// Reading
// =============================================================================================

fn parse_package(
    files: &FileSet,
    options: &ParseOptions,
    diags: &mut Diagnostics,
) -> Result<Codeplug, Fatal> {
    // All files are read from the folder holding Channels.csv, never mixed from several.
    let Some(file) = channels_file(files) else {
        return Err(missing_channels_file(files).into());
    };
    let dir = directory_of(&file.path).to_string();
    let dir = dir.as_str();
    let others = files
        .iter()
        .filter(|f| f.name().eq_ignore_ascii_case(CHANNELS_CSV) && f.path != file.path);
    for other in others {
        diags.push(
            Diagnostic::new(
                Code::DuplicateFile,
                format!(
                    "{CHANNELS_CSV} was found in several folders; using {} and ignoring {}",
                    file.path, other.path
                ),
            )
            .file(&other.path)
            .help("Give plungle one export folder at a time to choose which codeplug is read."),
        );
    }

    let mut codeplug = Codeplug {
        source: Some(DRIVER_ID.to_string()),
        ..Codeplug::default()
    };
    let priority = load_optional(files, dir, PRIORITY_CSV, Severity::Warning, options, diags);
    let contacts = load_optional(files, dir, CONTACTS_CSV, Severity::Info, options, diags);
    let channels = load_table(files, dir, CHANNELS_CSV, options, diags)?;

    let mut talkgroup_names = NameTable::default();
    if let Some(table) = &priority {
        codeplug.talkgroups = parse_priority_contacts(table, &mut talkgroup_names, diags);
    }
    let mut file_extras: BTreeMap<String, String> = BTreeMap::new();
    if let Some(table) = &channels {
        let mut context = ChannelContext::new(&codeplug.talkgroups, &talkgroup_names);
        codeplug.channels = parse_channels(table, &mut context, &mut file_extras, diags);
        codeplug.talkgroup_lists = context.lists;
    }
    if let Some(table) = &contacts {
        keep_address_book(table, &mut file_extras, diags);
    }
    if !file_extras.is_empty() {
        codeplug.extras.insert(DRIVER_ID.to_string(), file_extras);
    }
    Ok(codeplug)
}

/// Longest piece of file content quoted in a message.
const MAX_QUOTED: usize = 60;

fn shorten(text: &str) -> String {
    if text.chars().count() <= MAX_QUOTED {
        text.to_string()
    } else {
        let cut: String = text.chars().take(MAX_QUOTED).collect();
        format!("{cut}…")
    }
}

/// Where a row came from, for diagnostics, plus the diagnostics sink. One is made per row.
struct Row<'a> {
    file: &'a str,
    line: u64,
    kind: ItemKind,
    name: String,
    id: Option<Id>,
    diags: &'a mut Diagnostics,
}

impl<'a> Row<'a> {
    fn new(table: &'a Table, line: u64, kind: ItemKind, diags: &'a mut Diagnostics) -> Self {
        Row {
            file: &table.file,
            line,
            kind,
            name: String::new(),
            id: None,
            diags,
        }
    }

    fn diag(&self, code: Code, column: &str, message: String) -> Diagnostic {
        let mut d = Diagnostic::new(code, message)
            .file(self.file)
            .line(self.line);
        if !column.is_empty() {
            d = d.column(column);
        }
        if let Some(id) = &self.id {
            d = d.item(self.kind, id.as_str(), &self.name);
        }
        d
    }

    /// Unwraps a parsed value; if it is bad, reports [`Code::InvalidValue`] and returns `default`
    /// (`used` says in words what the default means).
    fn soft<T>(
        &mut self,
        column: &str,
        raw: &str,
        parsed: Result<T, String>,
        default: T,
        used: &str,
        help: &str,
    ) -> T {
        match parsed {
            Ok(value) => value,
            Err(problem) => {
                let shown = if raw.trim().is_empty() {
                    "(empty)".to_string()
                } else {
                    shorten(raw.trim())
                };
                let d = self
                    .diag(
                        Code::InvalidValue,
                        column,
                        format!("{column}: {}; using {used}", shorten(&problem)),
                    )
                    .help(help)
                    .change(shown, used);
                self.diags.push(d);
                default
            }
        }
    }

    /// Reports that the whole row is unusable because of `problem` in `column`.
    fn skip(&mut self, column: &str, problem: &str, help: &str) {
        let who = if self.name.is_empty() {
            "A row".to_string()
        } else {
            format!("\"{}\"", shorten(&self.name))
        };
        let d = self
            .diag(
                Code::RecordSkipped,
                column,
                format!("{who} was skipped: {}", shorten(problem)),
            )
            .help(help);
        self.diags.push(d);
    }

    fn provenance(&self) -> Option<Provenance> {
        Some(Provenance {
            driver: DRIVER_ID.to_string(),
            file: self.file.to_string(),
            line: self.line,
        })
    }
}

/// Priority contacts by alias (with the line they are on), for the references in channel rows.
/// Later duplicates are reported and references keep resolving to the first.
#[derive(Default)]
struct NameTable {
    first: HashMap<String, (Id, u64)>,
}

/// The trimmed text of a cell; empty if the column is missing or the row is short.
fn cell(record: &Record, column: Option<usize>) -> &str {
    column.map_or("", |i| record.field(i)).trim()
}

// --- PriorityContacts.csv ----------------------------------------------------------------------

fn parse_priority_contacts(
    table: &Table,
    names: &mut NameTable,
    diags: &mut Diagnostics,
) -> Vec<Talkgroup> {
    if !csv_util::require_columns(table, &[PC_TYPE, PC_NAME, PC_ID], diags) {
        return Vec::new();
    }
    let (type_col, name_col, id_col) =
        (table.find(PC_TYPE), table.find(PC_NAME), table.find(PC_ID));
    let address: Vec<(&str, Option<usize>)> =
        PC_ADDRESS.iter().map(|c| (*c, table.find(c))).collect();
    report_unknown_columns(table, &PRIORITY_HEADER, diags);

    let mut ids = IdAllocator::new();
    let mut talkgroups = Vec::new();
    for record in &table.records {
        let mut row = Row::new(table, record.line, ItemKind::Talkgroup, diags);
        let name = cell(record, name_col).to_string();
        row.name = name.clone();
        if name.is_empty() {
            row.skip(
                PC_NAME,
                "the contact has no alias",
                "Give the contact an alias in the CPS.",
            );
            continue;
        }
        let raw_type = cell(record, type_col);
        let call_type = row.soft(
            PC_TYPE,
            raw_type,
            parse_call_type(raw_type),
            CallType::Group,
            "Group Call",
            "Call Type is All Call, Private Call or Group Call.",
        );
        // An all call has no ID in the CSV; its number is fixed.
        let number = if call_type == CallType::AllCall {
            DmrNumber::ALL_CALL
        } else {
            match DmrNumber::parse(cell(record, id_col)) {
                Ok(n) => n,
                Err(e) => {
                    row.skip(
                        PC_ID,
                        &format!("{} (a DMR ID is a number from 1 to 16777215)", e.0),
                        "Correct the Call ID in the CPS and export again.",
                    );
                    continue;
                }
            }
        };
        let id = ids.allocate(&name, "tg");
        row.id = Some(id.clone());
        if let Some((_, first_line)) = names.first.get(&name) {
            let d = row
                .diag(
                    Code::AmbiguousName,
                    PC_NAME,
                    format!(
                        "another priority contact is already called \"{}\" (line {first_line}); channels that use the name get the first one",
                        shorten(&name)
                    ),
                )
                .help("Rename one of them in the CPS; the CPS refers to contacts by alias.");
            row.diags.push(d);
        } else {
            names.first.insert(name.clone(), (id.clone(), record.line));
        }
        if name.eq_ignore_ascii_case("none") {
            let d = row
                .diag(
                    Code::AmbiguousName,
                    PC_NAME,
                    "this contact is called \"None\", which channels also use for \"no contact\"; channels that use it are read as having none".to_string(),
                )
                .help("Rename the contact in the CPS.");
            row.diags.push(d);
        }
        let mut values = BTreeMap::new();
        for (column, index) in &address {
            let value = cell(record, *index);
            if !value.is_empty() {
                values.insert(column.to_string(), value.to_string());
            }
        }
        talkgroups.push(Talkgroup {
            id,
            name,
            number,
            call_type,
            alert: false,
            provenance: row.provenance(),
            extras: own_extras(values),
        });
    }
    talkgroups
}

fn parse_call_type(text: &str) -> Result<CallType, String> {
    match choice(text, &["All Call", "Private Call", "Group Call"])? {
        0 => Ok(CallType::AllCall),
        1 => Ok(CallType::Private),
        _ => Ok(CallType::Group),
    }
}

/// The index of the option equal to `text`, ignoring case and surrounding spaces.
fn choice(text: &str, options: &[&str]) -> Result<usize, String> {
    let t = text.trim();
    options
        .iter()
        .position(|o| o.eq_ignore_ascii_case(t))
        .ok_or_else(|| format!("\"{t}\" is not one of {}", options.join(", ")))
}

/// Wraps this driver's extras in the model's `driver id -> (field -> value)` shape.
fn own_extras(values: BTreeMap<String, String>) -> Extras {
    let mut extras = Extras::new();
    if !values.is_empty() {
        extras.insert(DRIVER_ID.to_string(), values);
    }
    extras
}

fn extra<'a>(extras: &'a Extras, key: &str) -> Option<&'a str> {
    extras.get(DRIVER_ID)?.get(key).map(String::as_str)
}

/// The CPS import expects exactly its own columns, so unknown ones are ignored (and said so).
fn report_unknown_columns(table: &Table, known: &[&str], diags: &mut Diagnostics) {
    for name in table.header() {
        if !name.trim().is_empty() && !known.iter().any(|k| csv_util::same_name(k, name)) {
            diags.push(
                Diagnostic::new(
                    Code::UnknownColumn,
                    format!(
                        "{} has a column \"{}\" that plungle does not know; its values were ignored",
                        table.file,
                        name.trim()
                    ),
                )
                .file(&table.file)
                .line(1)
                .column(name.trim()),
            );
        }
    }
}

// --- Contacts.csv ------------------------------------------------------------------------------

/// The address book has no model equivalent; its rows are kept verbatim for a same-driver round
/// trip (and said so, so nobody expects them in a converted codeplug).
fn keep_address_book(
    table: &Table,
    extras: &mut BTreeMap<String, String>,
    diags: &mut Diagnostics,
) {
    if table.records.is_empty() {
        return;
    }
    let file = table.file.as_str();
    let named: Vec<&String> = table
        .header()
        .iter()
        .filter(|h| !h.trim().is_empty())
        .collect();
    let expected = named.len() == CONTACTS_HEADER.len()
        && named
            .iter()
            .zip(CONTACTS_HEADER)
            .all(|(h, e)| csv_util::same_name(h, e));
    if !expected {
        diags.push(
            Diagnostic::new(
                Code::UnsupportedFeature,
                format!(
                    "{file} does not have the columns plungle expects, so its {} row(s) were not kept",
                    table.records.len()
                ),
            )
            .file(file)
            .line(1)
            .help("Add the contacts again in the Ailunce HD1 CPS after importing."),
        );
        return;
    }
    let lines: Vec<String> = table
        .records
        .iter()
        .map(|r| csv_util::format_record(r.fields(), ','))
        .collect();
    diags.push(csv_util::with_severity(
        Diagnostic::new(
            Code::UnsupportedFeature,
            format!(
                "{file} holds {} address book contact(s) (name, city, ...); they are kept for Ailunce HD1 output only",
                lines.len()
            ),
        )
        .file(file),
        Severity::Info,
    ));
    extras.insert(CONTACTS_CSV.to_string(), lines.join("\n"));
}

// --- Channels.csv ------------------------------------------------------------------------------

/// Where the columns of Channels.csv are, found by name.
struct ChannelColumns {
    number: Option<usize>,
    kind: usize,
    name: usize,
    rx: usize,
    tx: usize,
    power: Option<usize>,
    tot: Option<usize>,
    scan: Option<usize>,
    bandwidth: Option<usize>,
    rx_tone: Option<usize>,
    tx_tone: Option<usize>,
    authority: Option<usize>,
    admit: Option<usize>,
    slot: Option<usize>,
    color: Option<usize>,
    contacts: Option<usize>,
    group_lists: Vec<usize>,
}

impl ChannelColumns {
    fn locate(table: &Table, diags: &mut Diagnostics) -> Option<Self> {
        if !csv_util::require_columns(table, &[CH_TYPE, CH_NAME, CH_RX, CH_TX], diags) {
            return None;
        }
        let optional = [
            CH_POWER,
            CH_TOT,
            CH_SCAN,
            CH_BANDWIDTH,
            CH_RX_TONE,
            CH_TX_TONE,
            CH_AUTHORITY,
            CH_SLOT,
            CH_COLOR,
            CH_CONTACTS,
        ];
        csv_util::report_missing_optional(
            table,
            &optional,
            "the CPS defaults are assumed (high power, 75 s timeout, 25 kHz, no tones, TX allowed)",
            diags,
        );
        let mut known: Vec<String> = HEADER_BEFORE_LISTS
            .iter()
            .chain(&HEADER_AFTER_LISTS)
            .map(|s| s.to_string())
            .collect();
        known.extend((1..=MAX_GROUP_MEMBERS).map(|n| format!("{CH_GROUP_LIST} {n}")));
        let known: Vec<&str> = known.iter().map(String::as_str).collect();
        report_unknown_columns(table, &known, diags);

        let mut authorities = table
            .header()
            .iter()
            .enumerate()
            .filter(|(_, h)| csv_util::same_name(h, CH_AUTHORITY))
            .map(|(i, _)| i);
        Some(ChannelColumns {
            number: table.find(CH_NUMBER),
            kind: table.find(CH_TYPE)?,
            name: table.find(CH_NAME)?,
            rx: table.find(CH_RX)?,
            tx: table.find(CH_TX)?,
            power: table.find(CH_POWER),
            tot: table.find(CH_TOT),
            scan: table.find(CH_SCAN),
            bandwidth: table.find(CH_BANDWIDTH),
            rx_tone: table.find(CH_RX_TONE),
            tx_tone: table.find(CH_TX_TONE),
            authority: authorities.next(),
            admit: authorities.next(),
            slot: table.find(CH_SLOT),
            color: table.find(CH_COLOR),
            contacts: table.find(CH_CONTACTS),
            group_lists: (1..=MAX_GROUP_MEMBERS)
                .filter_map(|n| table.find(&format!("{CH_GROUP_LIST} {n}")))
                .collect(),
        })
    }
}

/// State shared by the rows of one Channels.csv.
struct ChannelContext<'a> {
    talkgroup_names: &'a NameTable,
    ids: IdAllocator,
    list_ids: IdAllocator,
    lists: Vec<TalkgroupList>,
    /// Existing list per member sequence: channels with the same members share one list.
    list_by_members: HashMap<Vec<Id>, Id>,
    /// The `Contacts` cell the CPS gives analog channels (the first all call), so that only
    /// other values are kept as extras.
    analog_contact: String,
    reduced_power: Vec<String>,
    has_digital: bool,
}

impl<'a> ChannelContext<'a> {
    fn new(talkgroups: &'a [Talkgroup], names: &'a NameTable) -> Self {
        let all_call = talkgroups
            .iter()
            .find(|t| t.call_type == CallType::AllCall)
            .map(|t| t.name.as_str());
        ChannelContext {
            talkgroup_names: names,
            ids: IdAllocator::new(),
            list_ids: IdAllocator::new(),
            lists: Vec::new(),
            list_by_members: HashMap::new(),
            analog_contact: contact_cell_text(all_call),
            reduced_power: Vec::new(),
            has_digital: false,
        }
    }

    /// The list with exactly these members, created on first use. The CSV gives group lists no
    /// names, so they are numbered ("Rx List 1"); the members say what they are.
    fn list_for(&mut self, members: Vec<Id>, provenance: Option<Provenance>) -> Id {
        if let Some(id) = self.list_by_members.get(&members) {
            return id.clone();
        }
        let name = format!("Rx List {}", self.lists.len() + 1);
        let id = self.list_ids.allocate(&name, "list");
        self.list_by_members.insert(members.clone(), id.clone());
        self.lists.push(TalkgroupList {
            id: id.clone(),
            name,
            talkgroups: members,
            provenance,
            extras: Extras::new(),
        });
        id
    }
}

/// `Priority Contacts: <alias>`, or `None` for no contact.
fn contact_cell_text(alias: Option<&str>) -> String {
    alias.map_or("None".to_string(), |a| format!("{CONTACT_PREFIX} {a}"))
}

fn parse_channels(
    table: &Table,
    context: &mut ChannelContext,
    file_extras: &mut BTreeMap<String, String>,
    diags: &mut Diagnostics,
) -> Vec<Channel> {
    let Some(cols) = ChannelColumns::locate(table, diags) else {
        return Vec::new();
    };
    let mut channels = Vec::new();
    for record in &table.records {
        let number = cell(record, cols.number);
        if number.to_ascii_uppercase().starts_with("VFO") {
            // The VFOs are not channels; keep the row so this driver can write it back.
            file_extras.insert(
                number.to_string(),
                csv_util::format_record(record.fields(), ','),
            );
        } else if let Some(channel) = parse_channel(table, &cols, record, context, diags) {
            channels.push(channel);
        }
    }
    if !context.reduced_power.is_empty() {
        let names = list_some(&context.reduced_power);
        diags.push(
            Diagnostic::new(
                Code::UnsupportedFeature,
                format!(
                    "{} channel(s) use Low or Mid power, whose wattage the Ailunce HD1 CPS does not state: {names}. They are treated as the default power when converting to other radios",
                    context.reduced_power.len()
                ),
            )
            .file(&table.file)
            .column(CH_POWER)
            .help("Set a power level in the target codeplug if these channels should transmit with less than full power."),
        );
    }
    if context.has_digital {
        diags.push(csv_util::with_severity(
            Diagnostic::new(
                Code::UnsupportedFeature,
                "The Ailunce HD1 export names each channel's DMR ID (\"ID Setting\") but not the ID number, so converted DMR channels use the radio's own ID",
            )
            .file(&table.file)
            .column("ID Setting")
            .help("Enter your DMR ID in the target radio's software after importing."),
            Severity::Info,
        ));
    }
    channels
}

/// Reads one row of Channels.csv. A row without a usable name, type, or frequency is skipped
/// (never guess a frequency); any other bad value is replaced by a safe default and reported.
fn parse_channel(
    table: &Table,
    cols: &ChannelColumns,
    record: &Record,
    context: &mut ChannelContext,
    diags: &mut Diagnostics,
) -> Option<Channel> {
    let mut row = Row::new(table, record.line, ItemKind::Channel, diags);
    let name = cell(record, Some(cols.name)).to_string();
    row.name = name.clone();
    if name.is_empty() {
        row.skip(
            CH_NAME,
            "the channel has no name",
            "Give the channel an alias in the CPS.",
        );
        return None;
    }
    let digital = match choice(cell(record, Some(cols.kind)), &[ANALOG, DIGITAL]) {
        Ok(kind) => kind == 1,
        Err(problem) => {
            row.skip(
                CH_TYPE,
                &problem,
                "Channel Type is Analog CH or Digital CH.",
            );
            return None;
        }
    };
    let mut frequencies = [Frequency::default(); 2];
    for (slot, (column, index)) in frequencies
        .iter_mut()
        .zip([(CH_RX, cols.rx), (CH_TX, cols.tx)])
    {
        match parse_frequency(cell(record, Some(index))) {
            Ok(f) => *slot = f,
            Err(problem) => {
                row.skip(
                    column,
                    &format!("{column}: {problem}"),
                    "Frequencies are in MHz, for example 146.52000. plungle never guesses a frequency; fix it in the CPS and export again.",
                );
                return None;
            }
        }
    }
    let [rx_frequency, tx_frequency] = frequencies;
    let id = context.ids.allocate(&name, "ch");
    row.id = Some(id.clone());

    let mut extras = BTreeMap::new();

    // Power has no wattage in the CSV: the level is an extra, the model gets the default.
    let raw = cell(record, cols.power);
    if cols.power.is_some() {
        let level = row.soft(
            CH_POWER,
            raw,
            choice(raw, &POWER_LEVELS).map(|i| POWER_LEVELS.get(i).copied().unwrap_or("High")),
            "High",
            "High (the CPS default)",
            "Tx Power is Low, Mid or High.",
        );
        if level != "High" {
            extras.insert(CH_POWER.to_string(), level.to_string());
            context.reduced_power.push(name.clone());
        }
    }
    let tx_timeout = match cols.tot {
        None => Timeout::Default,
        Some(_) => {
            let raw = cell(record, cols.tot);
            row.soft(
                CH_TOT,
                raw,
                parse_tot(raw),
                Timeout::Default,
                "the default timeout",
                "TOT is 15S to 600S in steps of 15, or Endless.",
            )
        }
    };
    let skip_all = match cols.scan {
        None => false,
        Some(_) => {
            let raw = cell(record, cols.scan);
            !row.soft(
                CH_SCAN,
                raw,
                choice(raw, &["No", "Yes"]).map(|i| i == 1),
                true,
                "Yes (scan this channel)",
                "Scan Add/Step is Yes or No on a channel.",
            )
        }
    };

    // TX permission. First "Tx Authority": Allow TX / Channel Free / Prohibit TX. Second: the
    // DMR admit criterion. An unreadable value becomes the most restrictive reading.
    let authority = match cols.authority {
        None => 0,
        Some(_) => {
            let raw = cell(record, cols.authority);
            row.soft(
                CH_AUTHORITY,
                raw,
                choice(raw, &["Allow TX", "Channel Free", "Prohibit TX"]),
                2,
                "Prohibit TX (receive only, to be safe)",
                "Tx Authority is Allow TX, Channel Free or Prohibit TX.",
            )
        }
    };
    let rx_only = authority == 2;
    let admit_raw = cell(record, cols.admit);
    let admit = match cols.admit {
        None => 0,
        Some(_) => row.soft(
            CH_AUTHORITY,
            admit_raw,
            choice(admit_raw, &["Always", "Color Code", "Channel free"]),
            2,
            "Channel free (transmit only when the channel is clear)",
            "The second Tx Authority is Always, Color Code or Channel free.",
        ),
    };
    let tx_permit = if digital {
        if admit == 1 && authority == 1 {
            let d = row
                .diag(
                    Code::UnsupportedFeature,
                    CH_AUTHORITY,
                    "this channel has both \"Channel Free\" and the \"Color Code\" TX authority, but plungle holds only one setting; the color code rule was kept"
                        .to_string(),
                )
                .help("Check the channel's TX authority in the target radio's software.");
            row.diags.push(d);
        }
        match (admit, authority) {
            (1, _) => TxPermit::SameColorCode,
            (2, _) | (_, 1) => TxPermit::ChannelFree,
            _ => TxPermit::Always,
        }
    } else {
        if admit != 0 {
            extras.insert(EXTRA_ADMIT.to_string(), admit_raw.to_string());
        }
        if authority == 1 {
            TxPermit::ChannelFree
        } else {
            TxPermit::Always
        }
    };

    let mode = if digital {
        context.has_digital = true;
        // A missing column was already reported once; the CPS defaults apply without more noise.
        let color_raw = cell(record, cols.color);
        let color_code = match cols.color {
            None => ColorCode::default(),
            Some(_) => row.soft(
                CH_COLOR,
                color_raw,
                parse_color_code(color_raw),
                ColorCode::new(1).unwrap_or_default(),
                "color code 1",
                "Color Code is a number from 0 to 15.",
            ),
        };
        let slot_raw = cell(record, cols.slot);
        let timeslot = match cols.slot {
            None => Timeslot::One,
            Some(_) => row.soft(
                CH_SLOT,
                slot_raw,
                choice(slot_raw, &["Slot1", "Slot2"])
                    .map(|i| if i == 1 { Timeslot::Two } else { Timeslot::One }),
                Timeslot::One,
                "Slot1",
                "Slot is Slot1 or Slot2.",
            ),
        };
        let talkgroup = contact_reference(&mut row, context, cell(record, cols.contacts));
        let mut members = Vec::new();
        for column in &cols.group_lists {
            let value = cell(record, Some(*column));
            if !value.is_empty() {
                members.extend(group_member(&mut row, context, value));
            }
        }
        let talkgroup_list =
            (!members.is_empty()).then(|| context.list_for(members, row.provenance()));
        Mode::Dmr(DmrSettings {
            timeslot,
            color_code,
            talkgroup,
            talkgroup_list,
            radio_id: None,
        })
    } else {
        let bandwidth_raw = cell(record, cols.bandwidth);
        let bandwidth = match cols.bandwidth {
            None => FmSettings::WIDE,
            Some(_) => row.soft(
                CH_BANDWIDTH,
                bandwidth_raw,
                parse_bandwidth(bandwidth_raw),
                FmSettings::NARROW,
                "12.5 kHz (narrow, to be safe)",
                "Band Width is 12.5K or 25K.",
            ),
        };
        let mut tone = |column: &str, index: Option<usize>| {
            let raw = cell(record, index);
            row.soft(
                column,
                raw,
                parse_tone(raw),
                None,
                "no tone",
                "Tones are None, a CTCSS frequency such as 100.0, or a DCS code such as D023N.",
            )
        };
        let rx_tone = tone(CH_RX_TONE, cols.rx_tone);
        let tx_tone = tone(CH_TX_TONE, cols.tx_tone);
        // The CPS gives analog channels a contact too; only an unusual one is worth keeping.
        let contact = cell(record, cols.contacts);
        if cols.contacts.is_some() && contact != context.analog_contact {
            extras.insert(CH_CONTACTS.to_string(), contact.to_string());
        }
        if cols
            .group_lists
            .iter()
            .any(|c| !cell(record, Some(*c)).is_empty())
        {
            let d = row
                .diag(
                    Code::UnsupportedFeature,
                    CH_GROUP_LIST,
                    "this analog channel has an RX group list, which only DMR channels can use; it was ignored".to_string(),
                )
                .help("Remove the list in the CPS if it is not needed.");
            row.diags.push(d);
        }
        Mode::Fm(FmSettings {
            bandwidth,
            squelch: Squelch::Default,
            rx_tone,
            tx_tone,
        })
    };

    // Everything else the model has no field for, only when it differs from the CPS default.
    for (column, analog_default, digital_default) in &EXTRA_COLUMNS {
        let default = if digital {
            digital_default
        } else {
            analog_default
        };
        let (Some(default), Some(index)) = (default, table.find(column)) else {
            continue;
        };
        let value = record.field(index);
        if !value.is_empty() && value != *default {
            extras.insert(column.to_string(), value.to_string());
        }
    }

    Some(Channel {
        id,
        name,
        rx_frequency,
        tx_frequency,
        rx_only,
        power: Power::Default,
        tx_timeout,
        tx_permit,
        scan: ChannelScan {
            skip_zone: false,
            skip_all,
            scan_list: None,
        },
        mode,
        provenance: row.provenance(),
        extras: own_extras(extras),
    })
}

/// The alias in a `Priority Contacts: <alias>` cell; `None` for no reference.
fn contact_alias(value: &str) -> Option<&str> {
    let alias = value.strip_prefix(CONTACT_PREFIX).unwrap_or(value).trim();
    (!alias.is_empty() && !alias.eq_ignore_ascii_case("none")).then_some(alias)
}

/// Resolves a `Contacts` cell. A name that matches nothing is reported and dropped.
fn contact_reference(row: &mut Row, context: &ChannelContext, value: &str) -> Option<Id> {
    let alias = contact_alias(value)?;
    resolve_contact(row, context, alias, CH_CONTACTS)
}

fn group_member(row: &mut Row, context: &ChannelContext, value: &str) -> Option<Id> {
    let alias = contact_alias(value)?;
    resolve_contact(row, context, alias, CH_GROUP_LIST)
}

fn resolve_contact(
    row: &mut Row,
    context: &ChannelContext,
    alias: &str,
    column: &str,
) -> Option<Id> {
    if let Some((id, _)) = context.talkgroup_names.first.get(alias) {
        return Some(id.clone());
    }
    let d = row
        .diag(
            Code::UnresolvedReference,
            column,
            format!(
                "{column} refers to \"{}\", which is not a priority contact; the reference was dropped",
                shorten(alias)
            ),
        )
        .help(format!(
            "Names must match exactly. Add the contact to {PRIORITY_CSV}, or correct the spelling."
        ));
    row.diags.push(d);
    None
}

// --- value parsers (CPS text -> model). Err carries a sentence about what is wrong -------------

fn parse_frequency(text: &str) -> Result<Frequency, String> {
    let f = Frequency::parse_mhz(text).map_err(|e| e.0)?;
    if f.hz() == 0 {
        return Err("frequency must be greater than zero".to_string());
    }
    Ok(f)
}

/// `12.5K` or `25K`.
fn parse_bandwidth(text: &str) -> Result<Frequency, String> {
    let t = text.trim();
    match t.strip_suffix(['K', 'k']).map(Frequency::parse_khz) {
        Some(Ok(f)) if f == FmSettings::NARROW || f == FmSettings::WIDE => Ok(f),
        _ => Err(format!("\"{t}\" is not 12.5K or 25K")),
    }
}

fn parse_color_code(text: &str) -> Result<ColorCode, String> {
    let t = text.trim();
    let value: u8 = t
        .parse()
        .map_err(|_| format!("\"{t}\" is not a color code (0-15)"))?;
    ColorCode::new(value).map_err(|e| e.0)
}

/// `75S`, or `Endless` for no timeout.
fn parse_tot(text: &str) -> Result<Timeout, String> {
    let t = text.trim();
    if t.eq_ignore_ascii_case(TOT_ENDLESS) {
        return Ok(Timeout::Off);
    }
    t.strip_suffix(['S', 's'])
        .and_then(|n| n.parse::<u32>().ok())
        .map(Timeout::Seconds)
        .ok_or_else(|| format!("\"{t}\" is not a number of seconds such as 75S, or Endless"))
}

/// `None`, a CTCSS frequency (`62.5`), or a DCS code (`D023N`).
fn parse_tone(text: &str) -> Result<Option<Tone>, String> {
    let t = text.trim();
    if t.eq_ignore_ascii_case("None") {
        return Ok(None);
    }
    if t.starts_with(['D', 'd']) {
        return DcsCode::parse(t)
            .map(|c| Some(Tone::Dcs(c)))
            .map_err(|e| e.0);
    }
    CtcssTone::parse_hz(t)
        .map(|c| Some(Tone::Ctcss(c)))
        .map_err(|e| e.0)
}

// =============================================================================================
// Writing
// =============================================================================================

/// How many names an aggregated message lists before saying "and N more".
const MAX_LISTED: usize = 8;

/// "A", "B", "C" and 12 more, for messages that name many items.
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

/// Items that will be written, in order, each with its final name; plus the same names by id.
struct Planned<'a, T> {
    items: Vec<(&'a T, String)>,
    names: HashMap<Id, String>,
}

fn generate_package(codeplug: &Codeplug, diags: &mut Diagnostics) -> FileSet {
    // Names are the references between the files, so they are fitted (length, encoding,
    // uniqueness) before anything is written.
    let talkgroups = plan_talkgroups(codeplug, diags);
    let channels = plan_channels(codeplug, diags);
    report_unsupported_data(codeplug, diags);

    let mut files = FileSet::new();
    let channel_text = channels_text(codeplug, &channels, &talkgroups, diags);
    files.put(CHANNELS_CSV, encode(CHANNELS_CSV, &channel_text, diags));
    let contacts: Vec<String> = extra(&codeplug.extras, CONTACTS_CSV)
        .map(|text| text.lines().map(str::to_string).collect())
        .unwrap_or_default();
    let contacts_text = lines_text(&CONTACTS_HEADER, true, Vec::new(), &contacts);
    files.put(CONTACTS_CSV, encode(CONTACTS_CSV, &contacts_text, diags));
    let priority_text = lines_text(&PRIORITY_HEADER, true, priority_rows(&talkgroups), &[]);
    files.put(PRIORITY_CSV, encode(PRIORITY_CSV, &priority_text, diags));
    files
}

/// Header, rows, and already formatted lines as CSV text with the CPS's line ending. The header
/// and every row end with an empty cell when `trailing` is set: the CPS ends each line with a
/// delimiter.
fn lines_text(header: &[&str], trailing: bool, rows: Vec<Vec<String>>, kept: &[String]) -> String {
    let eol = LINE_ENDING.as_str();
    let header: Vec<String> = header.iter().map(|h| h.to_string()).collect();
    let mut text = String::new();
    let mut push = |mut cells: Vec<String>| {
        if trailing {
            cells.push(String::new());
        }
        text.push_str(&csv_util::format_record(&cells, ','));
        text.push_str(eol);
    };
    push(header);
    for row in rows {
        push(row);
    }
    for line in kept {
        text.push_str(line);
        text.push_str(eol);
    }
    text
}

fn encode(file: &str, text: &str, diags: &mut Diagnostics) -> Vec<u8> {
    let output = OutputEncoding {
        encoding: ENCODING,
        bom: false,
    };
    text::encode(file, text, output, diags)
}

// --- planning: what is written, and under which names ------------------------------------------

/// A diagnostic about a name change, located at the item.
fn name_diag(
    code: Code,
    kind: ItemKind,
    id: &Id,
    original: &str,
    message: String,
    after: &str,
) -> Diagnostic {
    Diagnostic::new(code, message)
        .item(kind, id.as_str(), original)
        .field("name")
        .change(original, after)
}

/// Makes names fit the target: control characters, commas and quotes replaced (the CPS never
/// quotes, so a comma would shift the columns), empty names filled in, characters the encoding
/// cannot hold replaced, cut to [`MAX_NAME`] characters, and (if `unique`) made unique ignoring
/// case and different from `None`, because channel rows refer to contacts by alias. Each change
/// is reported.
fn fit_names(
    kind: ItemKind,
    items: &[(&Id, &str)],
    unique: bool,
    diags: &mut Diagnostics,
) -> Vec<String> {
    let noun = kind.noun();
    let mut used: Vec<String> = vec!["none".to_string()];
    let mut result = Vec::with_capacity(items.len());
    for (position, (id, original)) in items.iter().enumerate() {
        let mut name: String = original
            .chars()
            .map(|c| {
                if c.is_control() || c == ',' || c == '"' {
                    ' '
                } else {
                    c
                }
            })
            .collect();
        if name != *original {
            diags.push(name_diag(
                Code::NameRenamed,
                kind,
                id,
                original,
                format!("The {noun} name contains line breaks, commas or quotes, which the Ailunce HD1 CSV cannot hold; they were replaced with spaces"),
                &name,
            ));
        }
        if name.trim().is_empty() {
            let fallback = format!("{} {}", noun, position + 1);
            diags.push(name_diag(
                Code::NameRenamed,
                kind,
                id,
                original,
                format!("A {noun} has no name; it is called \"{fallback}\" in the output"),
                &fallback,
            ));
            name = fallback;
        }
        if let Some(fitted) = text::fit_to_encoding(&name, ENCODING) {
            diags.push(
                name_diag(
                    Code::EncodeReplaced,
                    kind,
                    id,
                    original,
                    format!("The {noun} name has characters the Ailunce HD1 CSV cannot store ({ENCODING}); they were replaced"),
                    &fitted,
                )
                .help("Use plain letters and digits if you want the name kept exactly."),
            );
            name = fitted;
        }
        if name.chars().count() > MAX_NAME {
            let short: String = name.chars().take(MAX_NAME).collect();
            diags.push(
                name_diag(
                    Code::NameTruncated,
                    kind,
                    id,
                    original,
                    format!("The {noun} name is longer than the {MAX_NAME} characters the Ailunce HD1 CPS allows; it was shortened"),
                    &short,
                )
                .help(format!("Give the {noun} a shorter name to choose the wording yourself.")),
            );
            name = short;
        }
        if unique && used.contains(&name.to_lowercase()) {
            let renamed = make_unique(&name, &used);
            diags.push(
                name_diag(
                    Code::NameRenamed,
                    kind,
                    id,
                    original,
                    format!("The name \"{name}\" is already taken or reserved (\"None\" means no contact, and capitals are ignored); a number was added so that references stay unambiguous"),
                    &renamed,
                )
                .help("Rename one of them to choose the wording yourself."),
            );
            name = renamed;
        }
        if unique {
            used.push(name.to_lowercase());
        }
        result.push(name);
    }
    result
}

/// `name` with " 2", " 3", ... appended (the name is cut to make room) until it is unused.
fn make_unique(name: &str, used: &[String]) -> String {
    for n in 2u32.. {
        let suffix = format!(" {n}");
        let room = MAX_NAME.saturating_sub(suffix.chars().count());
        let candidate: String = name.chars().take(room).chain(suffix.chars()).collect();
        if !used.contains(&candidate.to_lowercase()) {
            return candidate;
        }
    }
    name.to_string()
}

fn plan_talkgroups<'a>(codeplug: &'a Codeplug, diags: &mut Diagnostics) -> Planned<'a, Talkgroup> {
    let inputs: Vec<(&Id, &str)> = codeplug
        .talkgroups
        .iter()
        .map(|t| (&t.id, t.name.as_str()))
        .collect();
    let fitted = fit_names(ItemKind::Talkgroup, &inputs, true, diags);
    Planned {
        names: codeplug
            .talkgroups
            .iter()
            .zip(&fitted)
            .map(|(t, name)| (t.id.clone(), name.clone()))
            .collect(),
        items: codeplug.talkgroups.iter().zip(fitted).collect(),
    }
}

fn plan_channels<'a>(codeplug: &'a Codeplug, diags: &mut Diagnostics) -> Planned<'a, Channel> {
    // The HD1 has no AM: such channels cannot be written at all.
    let mut writable: Vec<&Channel> = Vec::new();
    for channel in &codeplug.channels {
        if matches!(channel.mode, Mode::Am(_)) {
            diags.push(
                Diagnostic::new(
                    Code::ItemDropped,
                    format!(
                        "Channel \"{}\" is an AM channel; the Ailunce HD1 only has FM and DMR channels, so it was left out",
                        channel.name
                    ),
                )
                .file(CHANNELS_CSV)
                .item(ItemKind::Channel, channel.id.as_str(), &channel.name)
                .help("Keep AM channels in a codeplug for a radio that supports AM."),
            );
        } else {
            writable.push(channel);
        }
    }
    let (kept, dropped) = writable
        .split_at_checked(MAX_CHANNELS)
        .unwrap_or((writable.as_slice(), &[]));
    if !dropped.is_empty() {
        let names: Vec<String> = dropped.iter().map(|c| c.name.clone()).collect();
        diags.push(
            Diagnostic::new(
                Code::ItemDropped,
                format!(
                    "The Ailunce HD1 CPS holds at most {MAX_CHANNELS} channels; the last {} were left out: {}",
                    dropped.len(),
                    list_some(&names)
                ),
            )
            .help(format!(
                "Remove channels you do not need, or split the codeplug into several. The first {MAX_CHANNELS} (in list order) were written."
            )),
        );
    }
    let inputs: Vec<(&Id, &str)> = kept.iter().map(|c| (&c.id, c.name.as_str())).collect();
    // Nothing refers to a channel by name, so duplicate channel names are left alone.
    let fitted = fit_names(ItemKind::Channel, &inputs, false, diags);
    Planned {
        names: kept
            .iter()
            .zip(&fitted)
            .map(|(c, name)| (c.id.clone(), name.clone()))
            .collect(),
        items: kept.iter().copied().zip(fitted).collect(),
    }
}

/// Data the CSV files have no place for, reported once each (information, not a warning, since
/// nothing that affects transmitting is lost).
fn report_unsupported_data(codeplug: &Codeplug, diags: &mut Diagnostics) {
    let mut note = |message: String, help: &str| {
        diags.push(Diagnostic::new(Code::DataNotWritten, message).help(help));
    };
    if !codeplug.zones.is_empty() {
        note(
            format!(
                "The Ailunce HD1 CSV export has no zones; {} zone(s) were not written",
                codeplug.zones.len()
            ),
            "Create the zones in the Ailunce HD1 CPS after importing.",
        );
    }
    let scan_list_refs = codeplug
        .channels
        .iter()
        .filter(|c| c.scan.scan_list.is_some())
        .count();
    if !codeplug.scan_lists.is_empty() || scan_list_refs > 0 {
        note(
            format!(
                "The Ailunce HD1 CSV export has no scan lists; {} scan list(s) and {scan_list_refs} channel setting(s) that use them were not written (only each channel's Scan Add flag is)",
                codeplug.scan_lists.len()
            ),
            "Set up scanning in the Ailunce HD1 CPS after importing.",
        );
    }
    let per_channel_ids = codeplug
        .channels
        .iter()
        .filter(|c| matches!(&c.mode, Mode::Dmr(d) if d.radio_id.is_some()))
        .count();
    if !codeplug.radio_ids.is_empty() || per_channel_ids > 0 {
        note(
            format!(
                "The Ailunce HD1 CSV files carry no DMR ID numbers; {} radio ID(s) and {per_channel_ids} channel setting(s) that use them were not written, so DMR channels use radio-1",
                codeplug.radio_ids.len()
            ),
            "Enter your DMR IDs in the Ailunce HD1 CPS after importing and choose them per channel.",
        );
    }
    let used_lists: Vec<&Id> = codeplug
        .channels
        .iter()
        .filter_map(|c| match &c.mode {
            Mode::Dmr(d) => d.talkgroup_list.as_ref(),
            _ => None,
        })
        .collect();
    let unused = codeplug
        .talkgroup_lists
        .iter()
        .filter(|l| !used_lists.contains(&&l.id))
        .count();
    if unused > 0 {
        note(
            format!(
                "The Ailunce HD1 stores talkgroup lists inside each DMR channel; {unused} list(s) that no DMR channel uses were not written"
            ),
            "Assign the list to a DMR channel if it should be kept.",
        );
    }
    let alerts = codeplug.talkgroups.iter().filter(|t| t.alert).count();
    if alerts > 0 {
        note(
            format!(
                "The Ailunce HD1 CSV has no alert setting for contacts; it was not written for {alerts} talkgroup(s)"
            ),
            "Set the alert in the Ailunce HD1 CPS if you need it.",
        );
    }
    let squelches = codeplug
        .channels
        .iter()
        .filter(|c| matches!(&c.mode, Mode::Fm(fm) if fm.squelch != Squelch::Default))
        .count();
    if squelches > 0 {
        note(
            format!(
                "The Ailunce HD1 CSV has no squelch level per channel; it was not written for {squelches} channel(s)"
            ),
            "Set the squelch level in the radio's menu.",
        );
    }
}

// --- PriorityContacts.csv ----------------------------------------------------------------------

fn priority_rows(talkgroups: &Planned<Talkgroup>) -> Vec<Vec<String>> {
    talkgroups
        .items
        .iter()
        .enumerate()
        .map(|(position, (talkgroup, name))| {
            let (call_type, call_id) = match talkgroup.call_type {
                CallType::AllCall => ("All Call", String::new()),
                CallType::Private => ("Private Call", talkgroup.number.value().to_string()),
                CallType::Group => ("Group Call", talkgroup.number.value().to_string()),
            };
            let mut row = vec![
                (position + 1).to_string(),
                call_type.to_string(),
                name.clone(),
            ];
            row.extend(
                PC_ADDRESS
                    .iter()
                    .map(|c| extra(&talkgroup.extras, c).unwrap_or_default().to_string()),
            );
            row.push(call_id);
            row
        })
        .collect()
}

// --- Channels.csv ------------------------------------------------------------------------------

/// The header of Channels.csv.
fn channel_header() -> Vec<String> {
    let mut header: Vec<String> = HEADER_BEFORE_LISTS.iter().map(|h| h.to_string()).collect();
    header.extend((1..=MAX_GROUP_MEMBERS).map(|n| format!("{CH_GROUP_LIST} {n}")));
    header.extend(HEADER_AFTER_LISTS.iter().map(|h| h.to_string()));
    header
}

/// The cells of one row, set by column name.
struct Cells<'a> {
    header: &'a [String],
    values: Vec<String>,
}

impl<'a> Cells<'a> {
    fn new(header: &'a [String]) -> Self {
        Cells {
            header,
            values: vec![String::new(); header.len()],
        }
    }

    /// Sets the `nth` (0-based) column called `column`; the file has two "Tx Authority".
    fn set_nth(&mut self, column: &str, nth: usize, value: impl Into<String>) {
        let position = self
            .header
            .iter()
            .enumerate()
            .filter(|(_, h)| *h == column)
            .nth(nth)
            .map(|(i, _)| i);
        if let Some(cell) = position.and_then(|i| self.values.get_mut(i)) {
            *cell = value.into();
        }
    }

    fn set(&mut self, column: &str, value: impl Into<String>) {
        self.set_nth(column, 0, value);
    }
}

/// Counts of defaults applied, reported once for all channels.
#[derive(Default)]
struct Totals {
    default_timeouts: usize,
}

/// All of Channels.csv: header, the two VFO rows, the channels, and empty rows up to the 3000
/// the CPS exports.
fn channels_text(
    codeplug: &Codeplug,
    channels: &Planned<Channel>,
    talkgroups: &Planned<Talkgroup>,
    diags: &mut Diagnostics,
) -> String {
    let header = channel_header();
    let lists: HashMap<&Id, &TalkgroupList> = codeplug
        .talkgroup_lists
        .iter()
        .map(|l| (&l.id, l))
        .collect();
    let all_call = talkgroups
        .items
        .iter()
        .find(|(t, _)| t.call_type == CallType::AllCall)
        .map(|(_, name)| name.as_str());
    let output = Output {
        talkgroup_names: &talkgroups.names,
        lists,
        analog_contact: contact_cell_text(all_call),
        model: codeplug.names(),
    };

    let mut kept: Vec<String> = VFO_ROWS
        .iter()
        .map(|(key, default)| extra(&codeplug.extras, key).unwrap_or(default).to_string())
        .collect();
    let mut totals = Totals::default();
    for (position, (channel, name)) in channels.items.iter().enumerate() {
        let cells = channel_cells(
            &header,
            channel,
            name,
            position + 1,
            &output,
            &mut totals,
            diags,
        );
        kept.push(csv_util::format_record(&cells, ','));
    }
    let blank = csv_util::format_record(&vec![String::new(); header.len()], ',');
    kept.extend(std::iter::repeat_n(
        blank,
        MAX_CHANNELS.saturating_sub(channels.items.len()),
    ));
    if totals.default_timeouts > 0 {
        diags.push(
            Diagnostic::new(
                Code::DefaultApplied,
                format!(
                    "{} channel(s) have no transmit timeout setting; the Ailunce HD1 CPS default {TOT_DEFAULT} was written",
                    totals.default_timeouts
                ),
            )
            .file(CHANNELS_CSV)
            .column(CH_TOT)
            .help("Set a timeout in the source codeplug if you want a different one."),
        );
    }
    // The header row already ends with its empty cell; the rows were formatted whole.
    let header: Vec<&str> = header.iter().map(String::as_str).collect();
    lines_text(&header, false, Vec::new(), &kept)
}

/// Output names of the things a channel refers to.
struct Output<'a> {
    talkgroup_names: &'a HashMap<Id, String>,
    lists: HashMap<&'a Id, &'a TalkgroupList>,
    analog_contact: String,
    model: crate::model::NameIndex,
}

/// A "value changed" warning for a channel, located at the channel and the CPS column.
fn changed(
    channel: &Channel,
    column: &str,
    field: &str,
    message: String,
    before: &str,
    after: &str,
) -> Diagnostic {
    Diagnostic::new(Code::ValueChanged, message)
        .file(CHANNELS_CSV)
        .column(column)
        .item(ItemKind::Channel, channel.id.as_str(), &channel.name)
        .field(field)
        .change(before, after)
}

fn channel_cells(
    header: &[String],
    channel: &Channel,
    name: &str,
    number: usize,
    output: &Output,
    totals: &mut Totals,
    diags: &mut Diagnostics,
) -> Vec<String> {
    let mut cells = Cells::new(header);
    let digital = matches!(channel.mode, Mode::Dmr(_));
    cells.set(CH_NUMBER, number.to_string());
    cells.set(CH_NAME, name);
    cells.set(CH_TYPE, if digital { DIGITAL } else { ANALOG });
    cells.set(
        CH_RX,
        frequency_cell(channel, CH_RX, "rx_frequency", channel.rx_frequency, diags),
    );
    cells.set(
        CH_TX,
        frequency_cell(channel, CH_TX, "tx_frequency", channel.tx_frequency, diags),
    );
    cells.set(CH_POWER, power_cell(channel, diags));
    cells.set(CH_TOT, tot_cell(channel, totals, diags));
    // No zones here, so a channel skipped in either kind of scan is simply not added.
    let skipped = channel.scan.skip_all || channel.scan.skip_zone;
    cells.set(CH_SCAN, if skipped { "No" } else { "Yes" });

    // TX permission: the first Tx Authority is Allow TX / Channel Free / Prohibit TX, the second
    // the DMR admit criterion (analog channels always have Always there).
    let permit = permit_for_hd1(channel, diags);
    let (authority, admit) = match (channel.rx_only, digital, permit) {
        (true, _, _) => ("Prohibit TX", admit_text(digital, permit)),
        (false, false, TxPermit::ChannelFree) => ("Channel Free", "Always"),
        (false, _, _) => ("Allow TX", admit_text(digital, permit)),
    };
    cells.set(CH_AUTHORITY, authority);
    cells.set_nth(CH_AUTHORITY, 1, admit);

    match &channel.mode {
        Mode::Fm(fm) => {
            cells.set(CH_BANDWIDTH, bandwidth_cell(channel, fm.bandwidth, diags));
            cells.set(
                CH_RX_TONE,
                tone_cell(channel, CH_RX_TONE, "rx_tone", fm.rx_tone, diags),
            );
            cells.set(
                CH_TX_TONE,
                tone_cell(channel, CH_TX_TONE, "tx_tone", fm.tx_tone, diags),
            );
            cells.set(
                CH_CONTACTS,
                extra(&channel.extras, CH_CONTACTS).unwrap_or(&output.analog_contact),
            );
        }
        Mode::Dmr(dmr) => {
            cells.set(CH_COLOR, dmr.color_code.value().to_string());
            cells.set(CH_SLOT, format!("Slot{}", u8::from(dmr.timeslot)));
            let contact = dmr
                .talkgroup
                .as_ref()
                .and_then(|id| reference_name(channel, id, output, diags));
            cells.set(CH_CONTACTS, contact_cell_text(contact));
            if let Some(list) = dmr
                .talkgroup_list
                .as_ref()
                .and_then(|id| output.lists.get(id))
            {
                for (n, member) in group_members(channel, list, output, diags)
                    .iter()
                    .enumerate()
                {
                    cells.set(
                        &format!("{CH_GROUP_LIST} {}", n + 1),
                        contact_cell_text(Some(member)),
                    );
                }
            }
        }
        // AM channels never get here (they are left out when planning).
        Mode::Am(_) => {}
    }

    // Columns without a model field: kept extras, else the CPS defaults.
    for (column, analog_default, digital_default) in &EXTRA_COLUMNS {
        let default = if digital {
            digital_default
        } else {
            analog_default
        };
        if let Some(default) = default {
            cells.set(column, extra(&channel.extras, column).unwrap_or(default));
        }
    }
    if !digital && let Some(raw) = extra(&channel.extras, EXTRA_ADMIT) {
        cells.set_nth(CH_AUTHORITY, 1, raw);
    }
    cells.values
}

/// The TX permit the HD1 can express. "Different tone/color code" have no equivalent; channel
/// free (transmit only when nobody else is) is the closest and more restrictive than "always",
/// so it is used and reported.
fn permit_for_hd1(channel: &Channel, diags: &mut Diagnostics) -> TxPermit {
    // A color-code rule means nothing on an FM channel; writing "always" would silently lift it.
    let analog_color_code =
        channel.tx_permit == TxPermit::SameColorCode && !matches!(channel.mode, Mode::Dmr(_));
    match channel.tx_permit {
        TxPermit::DifferentTone | TxPermit::DifferentColorCode => {
            diags.push(
                changed(
                    channel,
                    CH_AUTHORITY,
                    "tx_permit",
                    "The Ailunce HD1 has no such TX permit setting; \"channel free\" (transmit only when the channel is clear) is used, which is more restrictive".to_string(),
                    &format!("{:?}", channel.tx_permit),
                    "ChannelFree",
                )
                .help("Check the channel's TX authority in the Ailunce HD1 CPS before transmitting."),
            );
            TxPermit::ChannelFree
        }
        TxPermit::SameColorCode if analog_color_code => {
            diags.push(
                changed(
                    channel,
                    CH_AUTHORITY,
                    "tx_permit",
                    "A color-code TX rule does not apply to an FM channel; \"channel free\" (transmit only when the channel is clear) is used, which is more restrictive".to_string(),
                    "SameColorCode",
                    "ChannelFree",
                )
                .help("Check the channel's TX authority in the Ailunce HD1 CPS before transmitting."),
            );
            TxPermit::ChannelFree
        }
        permit => permit,
    }
}

/// The second `Tx Authority` cell.
fn admit_text(digital: bool, permit: TxPermit) -> &'static str {
    match (digital, permit) {
        (true, TxPermit::SameColorCode) => "Color Code",
        (true, TxPermit::ChannelFree) => "Channel free",
        _ => "Always",
    }
}

/// The output name of the referenced talkgroup. A reference to a talkgroup that is not in the
/// output is dropped and reported.
fn reference_name<'a>(
    channel: &Channel,
    id: &Id,
    output: &'a Output,
    diags: &mut Diagnostics,
) -> Option<&'a str> {
    if let Some(name) = output.talkgroup_names.get(id) {
        return Some(name.as_str());
    }
    let target = output
        .model
        .name(ItemKind::Talkgroup, id)
        .unwrap_or(id.as_str());
    diags.push(
        Diagnostic::new(
            Code::ReferenceDropped,
            format!(
                "Channel \"{}\" no longer refers to the talkgroup \"{target}\" because it is not in the output",
                channel.name
            ),
        )
        .file(CHANNELS_CSV)
        .item(ItemKind::Channel, channel.id.as_str(), &channel.name)
        .change(target, "None"),
    );
    None
}

/// The output names of a channel's list members: the first 33 that exist; the rest are reported.
fn group_members<'a>(
    channel: &Channel,
    list: &TalkgroupList,
    output: &'a Output,
    diags: &mut Diagnostics,
) -> Vec<&'a str> {
    let mut members: Vec<&str> = Vec::new();
    let mut overflow: Vec<String> = Vec::new();
    for id in &list.talkgroups {
        if members.len() >= MAX_GROUP_MEMBERS {
            overflow.push(
                output
                    .model
                    .name(ItemKind::Talkgroup, id)
                    .unwrap_or(id.as_str())
                    .to_string(),
            );
        } else if let Some(name) = reference_name(channel, id, output, diags) {
            members.push(name);
        }
    }
    if !overflow.is_empty() {
        diags.push(
            Diagnostic::new(
                Code::ReferenceDropped,
                format!(
                    "Channel \"{}\" can have {MAX_GROUP_MEMBERS} talkgroups in its group list; the last {} were removed from it: {}",
                    channel.name,
                    overflow.len(),
                    list_some(&overflow)
                ),
            )
            .file(CHANNELS_CSV)
            .item(ItemKind::Channel, channel.id.as_str(), &channel.name)
            .help("Split the list over several channels, or remove talkgroups from it."),
        );
    }
    members
}

/// MHz with 5 decimals, no padding. A frequency with finer resolution than 10 Hz is rounded and
/// reported.
fn frequency_cell(
    channel: &Channel,
    column: &str,
    field: &str,
    frequency: Frequency,
    diags: &mut Diagnostics,
) -> String {
    let mut used = frequency;
    if !frequency.fits_mhz_decimals(5) {
        used = Frequency::from_hz(frequency.hz().saturating_add(5) / 10 * 10);
        diags.push(changed(
            channel,
            column,
            field,
            format!(
                "{frequency} has more precision than the Ailunce HD1 CSV (10 Hz steps); it was rounded"
            ),
            &frequency.to_string(),
            &used.to_string(),
        ));
    }
    used.format_mhz(5)
}

/// `Low`, `Mid` or `High`. The default power is the level kept from an HD1 export, else `High`
/// (the CPS default). An explicit wattage becomes the highest level that does not exceed it (never
/// more than requested), or `Low` with a warning if even that is more.
fn power_cell(channel: &Channel, diags: &mut Diagnostics) -> String {
    let requested = match channel.power {
        Power::Default => {
            let kept = extra(&channel.extras, CH_POWER);
            return kept
                .filter(|k| POWER_LEVELS.contains(k))
                .unwrap_or("High")
                .to_string();
        }
        Power::Milliwatts(mw) => mw,
    };
    let table = if channel.tx_frequency <= VHF_MAX {
        VHF_MW
    } else {
        UHF_MW
    };
    let best = table.iter().rposition(|mw| *mw <= requested);
    let index = best.unwrap_or(0);
    let level_mw = table.get(index).copied().unwrap_or(0);
    let level = POWER_LEVELS.get(index).copied().unwrap_or("Low");
    if level_mw != requested {
        let used = format!("{level} (about {})", Power::Milliwatts(level_mw));
        let message = if best.is_none() {
            format!(
                "Power {} is below the lowest Ailunce HD1 level; {used} is used, which is more than requested",
                Power::Milliwatts(requested)
            )
        } else {
            format!(
                "Power {} is not an Ailunce HD1 level (Low, Mid, High); {used}, the highest level that does not exceed it, is used",
                Power::Milliwatts(requested)
            )
        };
        diags.push(
            changed(
                channel,
                CH_POWER,
                "power",
                message,
                &Power::Milliwatts(requested).to_string(),
                &used,
            )
            .help("The wattages of the HD1 levels (VHF 1/5/10 W, UHF 1/4/8 W) come from the radio's specifications and are not measured."),
        );
    }
    level.to_string()
}

/// `15S` to `600S` in steps of 15, `Endless` for none. Other values are rounded *down* to a step
/// (a shorter timeout is the safer one), except under 15 s, which becomes 15 s because `Endless`
/// would mean no timeout at all.
fn tot_cell(channel: &Channel, totals: &mut Totals, diags: &mut Diagnostics) -> String {
    let seconds = match channel.tx_timeout {
        Timeout::Off | Timeout::Seconds(0) => return TOT_ENDLESS.to_string(),
        Timeout::Default => {
            totals.default_timeouts += 1;
            return TOT_DEFAULT.to_string();
        }
        Timeout::Seconds(s) => s,
    };
    let stepped = (seconds / TOT_STEP * TOT_STEP).clamp(TOT_STEP, TOT_MAX);
    if stepped != seconds {
        let reason = if seconds < TOT_STEP {
            format!("the shortest Ailunce HD1 timeout is {TOT_STEP} s")
        } else if seconds > TOT_MAX {
            format!("the longest Ailunce HD1 timeout is {TOT_MAX} s")
        } else {
            format!(
                "Ailunce HD1 timeouts are in steps of {TOT_STEP} s, so the next shorter one is used"
            )
        };
        diags.push(changed(
            channel,
            CH_TOT,
            "tx_timeout",
            format!(
                "The transmit timeout of {seconds} s cannot be used: {reason}; {stepped} s is used"
            ),
            &format!("{seconds} s"),
            &format!("{stepped} s"),
        ));
    }
    format!("{stepped}S")
}

/// `12.5K` or `25K`. Anything else becomes the next narrower one (never wider than requested).
fn bandwidth_cell(channel: &Channel, bandwidth: Frequency, diags: &mut Diagnostics) -> String {
    let (text, used) = if bandwidth >= FmSettings::WIDE {
        ("25K", FmSettings::WIDE)
    } else {
        ("12.5K", FmSettings::NARROW)
    };
    if bandwidth != used {
        diags.push(changed(
            channel,
            CH_BANDWIDTH,
            "bandwidth",
            format!("The Ailunce HD1 only has 12.5K and 25K channels; {text} is used"),
            &bandwidth.to_string(),
            &used.to_string(),
        ));
    }
    text.to_string()
}

/// A CTCSS tone or DCS code, or `None`. The CPS's CTCSS list is 62.5 Hz plus the standard tones
/// (assumed from the legacy notes and the fixture); another tone is dropped, because a wrong tone
/// would be worse than none, and reported. DCS codes are written as they are (the CPS's code
/// list is not documented).
fn tone_cell(
    channel: &Channel,
    column: &str,
    field: &str,
    tone: Option<Tone>,
    diags: &mut Diagnostics,
) -> String {
    match tone {
        None => "None".to_string(),
        Some(Tone::Dcs(code)) => code.format(),
        Some(Tone::Ctcss(t)) if t.is_standard() || t.decihertz() == 625 => t.format_hz(),
        Some(Tone::Ctcss(t)) => {
            diags.push(
                changed(
                    channel,
                    column,
                    field,
                    format!(
                        "The tone {t} is not in the Ailunce HD1 CPS's tone list; no tone is used"
                    ),
                    &t.to_string(),
                    "None",
                )
                .help("Choose one of the standard tones in the source codeplug."),
            );
            "None".to_string()
        }
    }
}
