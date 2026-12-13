//! Driver for the OpenGD77 CPS CSV export (`opengd77_rt3s`).
//!
//! The OpenGD77 CPS exports six CSV files: `Channels.csv`, `Contacts.csv`, `TG_Lists.csv`,
//! `Zones.csv`, `APRS.csv` and `DTMF.csv`. The format, its vocabularies, and what is verified
//! versus guessed are documented in `docs/radios/opengd77_rt3s.md`; read that first.
//!
//! How the pieces fit:
//!
//! * **Reading** turns each file into a [`Table`], finds its columns by header name (the
//!   `*Columns` structs), converts rows into model items, and finally resolves the names the
//!   files use to refer to each other (zone members, a channel's contact and TG list) into ids.
//! * **Writing** first decides which items fit the radio and what their names will be (names are
//!   the references between files, so they must be unique and short enough), then renders each
//!   file. Everything plungle changes or leaves out is reported as a diagnostic.
//! * Columns plungle's model has no field for (talker alias, VOX, location, ...) are kept in
//!   `extras["opengd77_rt3s"]` of the item, but only when they differ from the CPS default, so a
//!   same-driver round trip reproduces them and the JSON stays small.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::csv_util::{self, Record, Table};
use super::{Detection, Driver, DriverInfo, GenerateOptions, Limits, ParseOptions};
use crate::diagnostics::{Code, Diagnostic, Diagnostics, Fatal, ItemKind, Severity};
use crate::model::{
    CallType, Channel, ChannelScan, Codeplug, DmrSettings, Extras, FmSettings, Id, IdAllocator,
    Mode, ModeKind, Provenance, Talkgroup, TalkgroupList, TxPermit, Zone,
};
use crate::package::FileSet;
use crate::text::{self, LineEnding, OutputEncoding, TextEncoding};
use crate::values::{
    ColorCode, CtcssTone, DcsCode, DmrNumber, Frequency, Power, Squelch, Timeout, Timeslot, Tone,
};

/// The driver's id, also the key of its entries in `extras`.
pub const DRIVER_ID: &str = "opengd77_rt3s";

/// Encoding assumed for input that is not UTF-8, and used for output. The fixture is pure ASCII,
/// so the real CPS encoding is unknown (docs/radios/opengd77_rt3s.md); Windows-1252 is what a
/// Windows program writes for Western names.
const ENCODING: TextEncoding = TextEncoding::WINDOWS_1252;

/// Line ending of generated files. The fixture has LF, but git normalized it (see CONTINUITY.md,
/// "Fixture line endings are not original"); the legacy driver wrote CRLF and the CPS is a
/// Windows program. Change this one constant if a fresh export proves otherwise.
const LINE_ENDING: LineEnding = LineEnding::CrLf;

// File names, exactly as the CPS writes and expects them.
const CHANNELS_CSV: &str = "Channels.csv";
const CONTACTS_CSV: &str = "Contacts.csv";
const TG_LISTS_CSV: &str = "TG_Lists.csv";
const ZONES_CSV: &str = "Zones.csv";
const APRS_CSV: &str = "APRS.csv";
const DTMF_CSV: &str = "DTMF.csv";

// Limits (docs/radios/opengd77_rt3s.md, "Limits"; the conservative value where sources differ).
const MAX_CHANNELS: usize = 1024;
const MAX_CHANNEL_NAME: usize = 15;
const MAX_ZONES: usize = 68;
const MAX_ZONE_NAME: usize = 15;
const MAX_CHANNELS_PER_ZONE: usize = 80;
const MAX_CONTACTS: usize = 1024;
const MAX_CONTACT_NAME: usize = 16;
const MAX_TG_LISTS: usize = 76;
const MAX_TG_LIST_NAME: usize = 15;
const MAX_CONTACTS_PER_TG_LIST: usize = 32;

/// Frequencies the OpenGD77 radios can have in a channel: the VHF and UHF bands of the
/// MD-UV380-class hardware, deliberately wide (UNVERIFIED; the real limit depends on the radio
/// model and firmware, and the CPS does not check the license). Channels outside these ranges
/// (or at 0 Hz) cannot be real OpenGD77 channels and are left out when generating.
const FREQUENCY_RANGES: [(Frequency, Frequency); 2] = [
    (Frequency::from_mhz(127), Frequency::from_mhz(178)),
    (Frequency::from_mhz(380), Frequency::from_mhz(564)),
];

/// OpenGD77 power levels `P1`..`P9` in milliwatts (`Master` and `-W+` have no fixed value).
const POWER_LEVELS: [u32; 9] = [50, 250, 500, 750, 1000, 2000, 3000, 4000, 5000];

/// Transmit timeout steps: the firmware stores TOT in units of 15 s, 15-495 s (`0` = none).
const TOT_STEP: u32 = 15;
const TOT_MAX: u32 = 495;

// Channels.csv columns (28), spelled exactly as in the CPS header, irregularities included.
const CH_NUMBER: &str = "Channel Number";
const CH_NAME: &str = "Channel Name";
const CH_TYPE: &str = "Channel Type";
const CH_RX: &str = "Rx Frequency";
const CH_TX: &str = "Tx Frequency";
const CH_BANDWIDTH: &str = "Bandwidth (kHz)";
const CH_COLOUR: &str = "Colour Code";
const CH_TIMESLOT: &str = "Timeslot";
const CH_CONTACT: &str = "Contact";
const CH_TG_LIST: &str = "TG List";
const CH_RX_TONE: &str = "RX Tone";
const CH_TX_TONE: &str = "TX Tone";
const CH_SQUELCH: &str = "Squelch";
const CH_POWER: &str = "Power";
const CH_RX_ONLY: &str = "Rx Only";
const CH_ZONE_SKIP: &str = "Zone Skip";
const CH_ALL_SKIP: &str = "All Skip";
const CH_TOT: &str = "TOT";

const CHANNEL_COLUMNS: [&str; 28] = [
    CH_NUMBER,
    CH_NAME,
    CH_TYPE,
    CH_RX,
    CH_TX,
    CH_BANDWIDTH,
    CH_COLOUR,
    CH_TIMESLOT,
    CH_CONTACT,
    CH_TG_LIST,
    "DMR ID",
    "TS1_TA_Tx",
    "TS2_TA_Tx ID",
    CH_RX_TONE,
    CH_TX_TONE,
    CH_SQUELCH,
    CH_POWER,
    CH_RX_ONLY,
    CH_ZONE_SKIP,
    CH_ALL_SKIP,
    CH_TOT,
    "VOX",
    "No Beep",
    "No Eco",
    "APRS",
    "Latitude",
    "Longitude",
    "Use location",
];

/// Channels.csv columns plungle has no model field for, with the value the CPS writes by
/// default on an analog and on a digital row. They live in `extras` when they differ.
const CHANNEL_EXTRA_DEFAULTS: [(&str, &str, &str); 10] = [
    ("DMR ID", "", "None"),
    ("TS1_TA_Tx", "", "Off"),
    ("TS2_TA_Tx ID", "", "Off"),
    ("VOX", "Off", "Off"),
    ("No Beep", "No", "No"),
    ("No Eco", "No", "No"),
    ("APRS", "None", "None"),
    ("Latitude", "0", "0"),
    ("Longitude", "0", "0"),
    ("Use location", "No", "No"),
];

/// Extras key for a power of `-W+` (user-set power with unknown wattage).
const EXTRA_POWER: &str = "Power";
const POWER_USER_SET: &str = "-W+";

// Contacts.csv, TG_Lists.csv, Zones.csv, APRS.csv, DTMF.csv columns.
const CONTACT_NAME: &str = "Contact Name";
const CONTACT_ID: &str = "ID";
const CONTACT_TYPE: &str = "ID Type";
const CONTACT_TS_OVERRIDE: &str = "TS Override";
const CONTACT_COLUMNS: [&str; 4] = [CONTACT_NAME, CONTACT_ID, CONTACT_TYPE, CONTACT_TS_OVERRIDE];
const CONTACT_TS_OVERRIDE_DEFAULT: &str = "Disabled";

const TG_LIST_NAME: &str = "TG List Name";
const TG_LIST_MEMBER: &str = "Contact";
const ZONE_NAME: &str = "Zone Name";
const ZONE_MEMBER: &str = "Channel";

const APRS_COLUMNS: [&str; 14] = [
    "APRS config Name",
    "SSID",
    "Via1",
    "Via1 SSID",
    "Via2",
    "Via2 SSID",
    "Icon table",
    "Icon",
    "Comment text",
    "Ambiguity",
    "Use position",
    "Latitude",
    "Longitude",
    "Baud rate setting",
];
const DTMF_COLUMNS: [&str; 2] = ["Contact Name", "Code"];

/// The OpenGD77 CPS driver. Stateless; see [`INFO`] for what it declares.
pub struct OpenGd77;

static INFO: DriverInfo = DriverInfo {
    id: DRIVER_ID,
    name: "OpenGD77 CPS",
    radios: &[
        "Retevis RT3S",
        "Radioddity GD-77 (untested)",
        "Radioddity GD-77S (untested)",
        "Radioddity DM-1801 (untested)",
        "Radioddity RD-5R (untested)",
        "Baofeng DM-1701 (untested)",
    ],
    cps: "OpenGD77 CPS R2024.09.13.02 (firmware 20240908)",
    can_parse: true,
    can_generate: true,
    limits: Limits {
        modes: &[ModeKind::Fm, ModeKind::Dmr],
        // Wide sanity ranges, see FREQUENCY_RANGES.
        frequency_ranges: &FREQUENCY_RANGES,
        channels: Some(MAX_CHANNELS),
        channel_name_len: Some(MAX_CHANNEL_NAME),
        zones: Some(MAX_ZONES),
        zone_name_len: Some(MAX_ZONE_NAME),
        channels_per_zone: Some(MAX_CHANNELS_PER_ZONE),
        // The CSV has no scan lists and no radio IDs. They are left unlimited here because
        // `generate` already reports what it cannot write (as information, not an error).
        scan_lists: None,
        scan_list_name_len: None,
        channels_per_scan_list: None,
        talkgroups: Some(MAX_CONTACTS),
        talkgroup_name_len: Some(MAX_CONTACT_NAME),
        talkgroup_lists: Some(MAX_TG_LISTS),
        talkgroup_list_name_len: Some(MAX_TG_LIST_NAME),
        talkgroups_per_list: Some(MAX_CONTACTS_PER_TG_LIST),
        radio_ids: None,
        radio_id_name_len: None,
    },
    default_encoding: ENCODING,
    files: &[
        CHANNELS_CSV,
        CONTACTS_CSV,
        TG_LISTS_CSV,
        ZONES_CSV,
        APRS_CSV,
        DTMF_CSV,
    ],
    export_instructions: "1. Open your codeplug in the OpenGD77 CPS.\n\
        2. Choose **File > CSV > Export to CSV** and pick an **empty folder**.\n\
        3. Give plungle that folder (or all six files: `Channels.csv`, `Contacts.csv`, \
        `TG_Lists.csv`, `Zones.csv`, `APRS.csv`, `DTMF.csv`).",
    import_instructions: "1. Put the generated CSV files in one folder; keep their names.\n\
        2. Close any program that has them open (a spreadsheet locks them).\n\
        3. In the OpenGD77 CPS choose **File > CSV > Import from CSV** and select the folder. \
        This replaces the contacts, TG lists, channels, and zones of the open codeplug.\n\
        4. Check the result and save under a new name before writing it to the radio.",
};

impl Driver for OpenGd77 {
    fn info(&self) -> &DriverInfo {
        &INFO
    }

    fn detect(&self, files: &FileSet) -> Detection {
        let dir = channels_files(files)
            .first()
            .map(|f| directory_of(&f.path).to_string());
        if let Some(file) = channels_files(files).first() {
            // Only the header row matters, but decoding the whole file is simplest.
            let mut scratch = Diagnostics::new();
            if let Ok(decoded) = text::decode(&file.path, &file.bytes, ENCODING, None, &mut scratch)
            {
                let header = decoded.text.lines().next().unwrap_or("").to_lowercase();
                if header.contains("channel number") && header.contains("colour code") {
                    return Detection::Certain;
                }
            }
        }
        let Some(dir) = dir else {
            return Detection::No;
        };
        let present = INFO
            .files
            .iter()
            .filter(|name| files.get(&join_path(&dir, name)).is_some())
            .count();
        if present >= 3 {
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
// Reading
// =============================================================================================

fn parse_package(
    files: &FileSet,
    options: &ParseOptions,
    diags: &mut Diagnostics,
) -> Result<Codeplug, Fatal> {
    // Channels.csv is the one file without which there is nothing to convert. All files are
    // read from the folder that holds it, never mixed from several folders.
    let Some(dir) = choose_directory(files, diags) else {
        return Err(missing_channels_file(files).into());
    };
    let dir = dir.as_str();
    let mut codeplug = Codeplug {
        source: Some(DRIVER_ID.to_string()),
        ..Codeplug::default()
    };

    // Missing optional files: a package without these is incomplete but still convertible.
    // (`Code::MissingFile` is an error by default; it is lowered to warning/info here.)
    let contacts = load_optional(files, dir, CONTACTS_CSV, Severity::Warning, options, diags);
    let tg_lists = load_optional(files, dir, TG_LISTS_CSV, Severity::Warning, options, diags);
    let zones = load_optional(files, dir, ZONES_CSV, Severity::Warning, options, diags);
    let aprs = load_optional(files, dir, APRS_CSV, Severity::Info, options, diags);
    let dtmf = load_optional(files, dir, DTMF_CSV, Severity::Info, options, diags);
    // A Channels.csv that cannot be decoded at all is fatal (garbage given as a channel list).
    let channels = load_table(files, dir, CHANNELS_CSV, options, diags)?;
    report_unused_files(files, dir, diags);

    // Files refer to each other by name, so read them in dependency order.
    let mut talkgroup_names = NameTable::new(ItemKind::Talkgroup);
    if let Some(table) = &contacts {
        codeplug.talkgroups = parse_contacts(table, &mut talkgroup_names, diags);
    }
    let mut list_names = NameTable::new(ItemKind::TalkgroupList);
    if let Some(table) = &tg_lists {
        codeplug.talkgroup_lists = parse_tg_lists(table, &talkgroup_names, &mut list_names, diags);
    }
    let mut channel_names = NameTable::new(ItemKind::Channel);
    if let Some(table) = &channels {
        let references = References {
            talkgroups: &talkgroup_names,
            lists: &list_names,
        };
        codeplug.channels = parse_channels(table, &references, &mut channel_names, diags);
    }
    if let Some(table) = &zones {
        codeplug.zones = parse_zones(table, &channel_names, diags);
    }

    // APRS and DTMF have no model fields; keep their rows for a same-driver round trip.
    let mut file_extras: BTreeMap<String, String> = BTreeMap::new();
    for (table, columns) in [(&aprs, &APRS_COLUMNS[..]), (&dtmf, &DTMF_COLUMNS[..])] {
        if let Some(table) = table {
            keep_rows(table, columns, &mut file_extras, diags);
        }
    }
    codeplug.extras = own_extras(file_extras);
    Ok(codeplug)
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

/// Every `Channels.csv` in the package (any folder, any capitalization), shortest path first.
fn channels_files(files: &FileSet) -> Vec<&crate::package::File> {
    let mut found: Vec<&crate::package::File> = files
        .iter()
        .filter(|f| f.name().eq_ignore_ascii_case(CHANNELS_CSV))
        .collect();
    found.sort_by(|a, b| (a.path.len(), &a.path).cmp(&(b.path.len(), &b.path)));
    found
}

/// The folder the export is read from: the one holding `Channels.csv`. If several folders do
/// (a zip of a parent folder), the one with the shortest path is used and the others are named
/// in a warning, so files of different exports are never mixed. `None`: no `Channels.csv`.
fn choose_directory(files: &FileSet, diags: &mut Diagnostics) -> Option<String> {
    let candidates = channels_files(files);
    let chosen = candidates.first()?;
    if candidates.len() > 1 {
        let all: Vec<&str> = candidates.iter().map(|f| f.path.as_str()).collect();
        diags.push(
            Diagnostic::new(
                Code::DuplicateFile,
                format!(
                    "{CHANNELS_CSV} was found in several folders ({}); using {}",
                    all.join(", "),
                    chosen.path
                ),
            )
            .file(&chosen.path)
            .help("Give plungle one export folder at a time to choose which codeplug is read."),
        );
    }
    Some(directory_of(&chosen.path).to_string())
}

/// Tells the user about CSV files in the package that were not read (other folders, other names).
fn report_unused_files(files: &FileSet, dir: &str, diags: &mut Diagnostics) {
    let used: Vec<String> = INFO
        .files
        .iter()
        .map(|name| join_path(dir, name).to_lowercase())
        .collect();
    for file in files.iter() {
        let path = file.path.to_lowercase();
        if path.ends_with(".csv") && !used.contains(&path) {
            diags.push(
                Diagnostic::new(
                    Code::UnusedFile,
                    format!(
                        "{} was not used; the OpenGD77 files are read from {}",
                        file.path,
                        if dir.is_empty() {
                            "the top folder"
                        } else {
                            dir
                        }
                    ),
                )
                .file(&file.path),
            );
        }
    }
}

/// The fatal error for a package without Channels.csv, listing what was found.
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
        "In the OpenGD77 CPS choose File > CSV > Export to CSV and pick an empty folder, then \
         give plungle that whole folder (or zip): Channels.csv, Contacts.csv, TG_Lists.csv, \
         Zones.csv, APRS.csv and DTMF.csv. File names must not be changed.",
    )
}

/// Reads one file of the package into a table. `Ok(None)`: the file is absent or has no header
/// (a diagnostic was recorded for the latter). `Err`: the file is not text at all.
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
/// `missing_severity`, and an undecodable file is an error diagnostic instead of a failure.
fn load_optional(
    files: &FileSet,
    dir: &str,
    name: &str,
    missing_severity: Severity,
    options: &ParseOptions,
    diags: &mut Diagnostics,
) -> Option<Table> {
    if files.get(&join_path(dir, name)).is_none() {
        let consequence = match name {
            CONTACTS_CSV => "DMR talkgroups are missing, so channels cannot refer to contacts",
            TG_LISTS_CSV => "there are no talkgroup lists",
            ZONES_CSV => "there are no zones",
            _ => "it is not needed for the channels",
        };
        diags.push(csv_util::with_severity(
            Diagnostic::new(
                Code::MissingFile,
                format!("{name} was not found; {consequence}"),
            )
            .file(name)
            .help(
                "The OpenGD77 CPS writes six CSV files (Export to CSV); include all of them \
                 when giving plungle the export.",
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

/// Longest piece of file content quoted in a message.
const MAX_QUOTED: usize = 60;

/// `text` cut to [`MAX_QUOTED`] characters with an ellipsis, so a message about a bad value never
/// contains a whole damaged line.
fn shorten(text: &str) -> String {
    if text.chars().count() <= MAX_QUOTED {
        text.to_string()
    } else {
        let cut: String = text.chars().take(MAX_QUOTED).collect();
        format!("{cut}…")
    }
}

/// Where a row came from, for diagnostics, plus the diagnostics sink. One is made per row.
struct RowReader<'a> {
    file: &'a str,
    line: u64,
    kind: ItemKind,
    name: String,
    id: Option<Id>,
    decimal_comma: bool,
    diags: &'a mut Diagnostics,
}

impl<'a> RowReader<'a> {
    fn new(table: &'a Table, line: u64, kind: ItemKind, diags: &'a mut Diagnostics) -> Self {
        RowReader {
            file: &table.file,
            line,
            kind,
            name: String::new(),
            id: None,
            decimal_comma: table.decimal_comma(),
            diags,
        }
    }

    /// A diagnostic located at this row (and `column`, if not empty).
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

    /// Numbers with a decimal comma (`;`-delimited files) are read as if they had a point.
    fn number_text(&self, raw: &str) -> String {
        if self.decimal_comma {
            raw.replace(',', ".")
        } else {
            raw.to_string()
        }
    }

    /// Unwraps a parsed value; if it is bad, reports [`Code::InvalidValue`] and returns `default`.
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
                let problem = shorten(&problem);
                let d = self
                    .diag(
                        Code::InvalidValue,
                        column,
                        format!("{column}: {problem}; using {used}"),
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
        let problem = shorten(problem);
        let d = self
            .diag(
                Code::RecordSkipped,
                column,
                format!("{who} was skipped: {problem}"),
            )
            .help(help);
        self.diags.push(d);
    }

    /// Finds the item a name in `column` refers to. A name that matches nothing is reported
    /// ([`Code::UnresolvedReference`]) and the reference is dropped.
    fn resolve(&mut self, names: &NameTable, column: &str, value: &str) -> Option<Id> {
        if let Some(id) = names.get(value) {
            return Some(id.clone());
        }
        let noun = names.kind.noun();
        let d = self
            .diag(
                Code::UnresolvedReference,
                column,
                format!(
                    "{column} \"{}\" does not match any {noun}; the reference was dropped",
                    shorten(value)
                ),
            )
            .help(format!(
                "Names must match exactly between files. Add the {noun} to {}, or correct the spelling.",
                names.file_hint()
            ));
        self.diags.push(d);
        None
    }
}

/// The first item of each name, for resolving name references, remembering where it was.
struct NameTable {
    kind: ItemKind,
    first: HashMap<String, (Id, u64)>,
}

impl NameTable {
    fn new(kind: ItemKind) -> Self {
        NameTable {
            kind,
            first: HashMap::new(),
        }
    }

    /// Registers `name` for `row.id`. A second item with the same name is reported
    /// ([`Code::AmbiguousName`]); references to the name keep resolving to the first.
    fn add(&mut self, name: &str, row: &mut RowReader) {
        let Some(id) = row.id.clone() else { return };
        if let Some((_, first_line)) = self.first.get(name) {
            let d = row
                .diag(
                    Code::AmbiguousName,
                    "",
                    format!(
                        "another {} is already named \"{}\" (line {first_line}); references to \
                         that name use the first one",
                        self.kind.noun(),
                        shorten(name)
                    ),
                )
                .help("Rename one of them in the CPS; the CPS itself refers to items by name.");
            row.diags.push(d);
        } else {
            self.first.insert(name.to_string(), (id, row.line));
        }
    }

    fn get(&self, name: &str) -> Option<&Id> {
        self.first.get(name).map(|(id, _)| id)
    }

    fn file_hint(&self) -> &'static str {
        match self.kind {
            ItemKind::Talkgroup => CONTACTS_CSV,
            ItemKind::TalkgroupList => TG_LISTS_CSV,
            _ => CHANNELS_CSV,
        }
    }
}

/// What a channel's `Contact` and `TG List` columns can refer to.
struct References<'a> {
    talkgroups: &'a NameTable,
    lists: &'a NameTable,
}

fn provenance(row: &RowReader) -> Option<Provenance> {
    Some(Provenance {
        driver: DRIVER_ID.to_string(),
        file: row.file.to_string(),
        line: row.line,
    })
}

/// Wraps a driver's extras in the model's `driver id -> (field -> value)` shape.
fn own_extras(values: BTreeMap<String, String>) -> Extras {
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

/// Columns whose name is `prefix` followed by digits ("Contact7", "Channel12"), in file order.
fn numbered_columns(table: &Table, prefix: &str) -> Vec<usize> {
    (0..table.header().len())
        .filter(|&i| {
            table
                .header()
                .get(i)
                .is_some_and(|h| is_numbered(h, prefix))
        })
        .collect()
}

fn is_numbered(name: &str, prefix: &str) -> bool {
    let name = name.trim();
    name.get(..prefix.len())
        .is_some_and(|p| p.eq_ignore_ascii_case(prefix))
        && name
            .get(prefix.len()..)
            .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()))
}

/// Values of columns `is_known` does not recognize, to be kept as extras (empty ones are not
/// worth keeping).
fn unknown_column_extras(
    table: &Table,
    record: &Record,
    is_known: fn(&str) -> bool,
    values: &mut BTreeMap<String, String>,
) {
    for (i, name) in table.header().iter().enumerate() {
        let value = record.field(i);
        if !name.trim().is_empty() && !is_known(name) && !value.is_empty() {
            values.insert(name.trim().to_string(), value.to_string());
        }
    }
}

// --- Contacts.csv ----------------------------------------------------------------------------

struct ContactColumns {
    name: usize,
    id: usize,
    call_type: Option<usize>,
}

fn is_contact_column(name: &str) -> bool {
    CONTACT_COLUMNS.iter().any(|c| csv_util::same_name(c, name))
}

fn parse_contacts(table: &Table, names: &mut NameTable, diags: &mut Diagnostics) -> Vec<Talkgroup> {
    if !csv_util::require_columns(table, &[CONTACT_NAME, CONTACT_ID], diags) {
        return Vec::new();
    }
    csv_util::report_missing_optional(
        table,
        &[CONTACT_TYPE, CONTACT_TS_OVERRIDE],
        "Group calls and no timeslot override are assumed",
        diags,
    );
    csv_util::report_unknown_columns(table, is_contact_column, "OpenGD77", diags);
    let (Some(name_col), Some(id_col)) = (table.find(CONTACT_NAME), table.find(CONTACT_ID)) else {
        return Vec::new();
    };
    let columns = ContactColumns {
        name: name_col,
        id: id_col,
        call_type: table.find(CONTACT_TYPE),
    };
    let ts_override = table.find(CONTACT_TS_OVERRIDE);

    let mut ids = IdAllocator::new();
    let mut talkgroups = Vec::new();
    for record in &table.records {
        let mut row = RowReader::new(table, record.line, ItemKind::Talkgroup, diags);
        let name = record.field(columns.name).to_string();
        row.name = name.clone();
        if name.trim().is_empty() {
            row.skip(
                CONTACT_NAME,
                "the contact has no name",
                "Give the contact a name in the CPS.",
            );
            continue;
        }
        let raw_id = record.field(columns.id);
        let number = match DmrNumber::parse(raw_id) {
            Ok(n) => n,
            Err(e) => {
                row.skip(
                    CONTACT_ID,
                    &format!("{} (a DMR ID is a number from 1 to 16777215)", e.0),
                    "Correct the ID in the CPS and export again.",
                );
                continue;
            }
        };
        row.id = Some(ids.allocate(&name, "tg"));
        let call_type = match columns.call_type {
            None => CallType::Group,
            Some(i) => {
                let raw = record.field(i);
                row.soft(
                    CONTACT_TYPE,
                    raw,
                    parse_call_type(raw),
                    CallType::Group,
                    "Group",
                    "ID Type is Group, Private or AllCall.",
                )
            }
        };

        let mut values = BTreeMap::new();
        if let Some(i) = ts_override {
            let raw = record.field(i);
            if raw != CONTACT_TS_OVERRIDE_DEFAULT {
                values.insert(CONTACT_TS_OVERRIDE.to_string(), raw.to_string());
            }
        }
        unknown_column_extras(table, record, is_contact_column, &mut values);

        warn_if_none(&name, &mut row);
        names.add(&name, &mut row);
        let Some(id) = row.id.clone() else { continue };
        talkgroups.push(Talkgroup {
            id,
            name,
            number,
            call_type,
            alert: false,
            provenance: provenance(&row),
            extras: own_extras(values),
        });
    }
    talkgroups
}

/// A contact or TG list called "None" cannot be told from "no contact" in a channel's cells.
fn warn_if_none(name: &str, row: &mut RowReader) {
    if name.trim().eq_ignore_ascii_case("none") {
        let noun = row.kind.noun();
        let d = row
            .diag(
                Code::AmbiguousName,
                "",
                format!(
                    "this {noun} is named \"None\", which the CSV also uses for \"no {noun}\"; channels that use it are read as having none"
                ),
            )
            .help(format!("Rename the {noun} in the CPS."));
        row.diags.push(d);
    }
}

fn parse_call_type(text: &str) -> Result<CallType, String> {
    let t = text.trim();
    if t.eq_ignore_ascii_case("Group") {
        Ok(CallType::Group)
    } else if t.eq_ignore_ascii_case("Private") {
        Ok(CallType::Private)
    } else if t.eq_ignore_ascii_case("AllCall") {
        Ok(CallType::AllCall)
    } else {
        Err(format!("\"{t}\" is not Group, Private or AllCall"))
    }
}

// --- TG_Lists.csv and Zones.csv --------------------------------------------------------------

fn is_tg_list_column(name: &str) -> bool {
    csv_util::same_name(name, TG_LIST_NAME) || is_numbered(name, TG_LIST_MEMBER)
}

fn is_zone_column(name: &str) -> bool {
    csv_util::same_name(name, ZONE_NAME) || is_numbered(name, ZONE_MEMBER)
}

fn parse_tg_lists(
    table: &Table,
    talkgroups: &NameTable,
    names: &mut NameTable,
    diags: &mut Diagnostics,
) -> Vec<TalkgroupList> {
    if !csv_util::require_columns(table, &[TG_LIST_NAME], diags) {
        return Vec::new();
    }
    csv_util::report_unknown_columns(table, is_tg_list_column, "OpenGD77", diags);
    let Some(name_col) = table.find(TG_LIST_NAME) else {
        return Vec::new();
    };
    let member_cols = numbered_columns(table, TG_LIST_MEMBER);

    let mut ids = IdAllocator::new();
    let mut lists = Vec::new();
    for record in &table.records {
        let mut row = RowReader::new(table, record.line, ItemKind::TalkgroupList, diags);
        let name = record.field(name_col).to_string();
        row.name = name.clone();
        if name.trim().is_empty() {
            row.skip(
                TG_LIST_NAME,
                "the list has no name",
                "Give the TG list a name in the CPS.",
            );
            continue;
        }
        row.id = Some(ids.allocate(&name, "tgl"));
        let mut members = Vec::new();
        for &col in &member_cols {
            let value = record.field(col);
            if value.is_empty() {
                continue;
            }
            let column = table.header().get(col).map_or("", |h| h.trim());
            if let Some(id) = row.resolve(talkgroups, column, value) {
                members.push(id);
            }
        }
        let mut values = BTreeMap::new();
        unknown_column_extras(table, record, is_tg_list_column, &mut values);
        warn_if_none(&name, &mut row);
        names.add(&name, &mut row);
        let Some(id) = row.id.clone() else { continue };
        lists.push(TalkgroupList {
            id,
            name,
            talkgroups: members,
            provenance: provenance(&row),
            extras: own_extras(values),
        });
    }
    lists
}

fn parse_zones(table: &Table, channels: &NameTable, diags: &mut Diagnostics) -> Vec<Zone> {
    if !csv_util::require_columns(table, &[ZONE_NAME], diags) {
        return Vec::new();
    }
    csv_util::report_unknown_columns(table, is_zone_column, "OpenGD77", diags);
    let Some(name_col) = table.find(ZONE_NAME) else {
        return Vec::new();
    };
    let member_cols = numbered_columns(table, ZONE_MEMBER);

    let mut ids = IdAllocator::new();
    let mut zones = Vec::new();
    for record in &table.records {
        let mut row = RowReader::new(table, record.line, ItemKind::Zone, diags);
        let name = record.field(name_col).to_string();
        row.name = name.clone();
        if name.trim().is_empty() {
            row.skip(
                ZONE_NAME,
                "the zone has no name",
                "Give the zone a name in the CPS.",
            );
            continue;
        }
        row.id = Some(ids.allocate(&name, "zone"));
        let mut members = Vec::new();
        for &col in &member_cols {
            let value = record.field(col);
            if value.is_empty() {
                continue;
            }
            let column = table.header().get(col).map_or("", |h| h.trim());
            if let Some(id) = row.resolve(channels, column, value) {
                members.push(id);
            }
        }
        let mut values = BTreeMap::new();
        unknown_column_extras(table, record, is_zone_column, &mut values);
        // Zone names are not referenced by anything, so duplicates are not a problem here.
        let Some(id) = row.id.clone() else { continue };
        zones.push(Zone {
            id,
            name,
            channels: members,
            provenance: provenance(&row),
            extras: own_extras(values),
        });
    }
    zones
}

// --- APRS.csv and DTMF.csv -------------------------------------------------------------------

/// Keeps the data rows of APRS.csv / DTMF.csv in the codeplug's extras (key: the file name, value:
/// the rows as comma-separated lines). They have no model fields, but the OpenGD77 CPS needs them
/// back. A file whose header is not the expected one is not understood; its rows are dropped with
/// a warning.
fn keep_rows(
    table: &Table,
    expected_header: &[&str],
    extras: &mut BTreeMap<String, String>,
    diags: &mut Diagnostics,
) {
    if table.records.is_empty() {
        return;
    }
    let file = table.file.as_str();
    let header_matches = table.header().len() == expected_header.len()
        && table
            .header()
            .iter()
            .zip(expected_header)
            .all(|(h, e)| csv_util::same_name(h, e));
    if !header_matches {
        diags.push(
            Diagnostic::new(
                Code::UnsupportedFeature,
                format!(
                    "{file} does not have the columns this version of plungle expects, so its {} row(s) were not kept",
                    table.records.len()
                ),
            )
            .file(file)
            .line(1)
            .help("Add the rows again in the OpenGD77 CPS after importing."),
        );
        return;
    }
    let lines: Vec<String> = table
        .records
        .iter()
        .map(|r| csv_util::format_record(r.fields(), ','))
        .collect();
    let name = file.rsplit('/').next().unwrap_or(file);
    extras.insert(name.to_string(), lines.join("\n"));
}

// --- Channels.csv ----------------------------------------------------------------------------

/// Where the columns of Channels.csv are, found by name. Required columns are plain indexes;
/// optional ones (missing in older CPS versions) are `None` and their defaults apply.
struct ChannelColumns {
    name: usize,
    kind: usize,
    rx: usize,
    tx: usize,
    bandwidth: Option<usize>,
    colour_code: Option<usize>,
    timeslot: Option<usize>,
    contact: Option<usize>,
    tg_list: Option<usize>,
    rx_tone: Option<usize>,
    tx_tone: Option<usize>,
    squelch: Option<usize>,
    power: Option<usize>,
    rx_only: Option<usize>,
    zone_skip: Option<usize>,
    all_skip: Option<usize>,
    tot: Option<usize>,
}

impl ChannelColumns {
    /// Finds the columns, reporting missing required ones (then `None`), missing optional ones
    /// and unknown ones.
    fn locate(table: &Table, diags: &mut Diagnostics) -> Option<ChannelColumns> {
        let required = [CH_NAME, CH_TYPE, CH_RX, CH_TX];
        if !csv_util::require_columns(table, &required, diags) {
            return None;
        }
        let optional: Vec<&str> = CHANNEL_COLUMNS
            .iter()
            .copied()
            .filter(|c| !required.contains(c) && *c != CH_NUMBER)
            .collect();
        csv_util::report_missing_optional(
            table,
            &optional,
            "OpenGD77 defaults are used for them",
            diags,
        );
        csv_util::report_unknown_columns(table, is_channel_column, "OpenGD77", diags);
        let find = |name: &str| table.find(name);
        Some(ChannelColumns {
            name: find(CH_NAME)?,
            kind: find(CH_TYPE)?,
            rx: find(CH_RX)?,
            tx: find(CH_TX)?,
            bandwidth: find(CH_BANDWIDTH),
            colour_code: find(CH_COLOUR),
            timeslot: find(CH_TIMESLOT),
            contact: find(CH_CONTACT),
            tg_list: find(CH_TG_LIST),
            rx_tone: find(CH_RX_TONE),
            tx_tone: find(CH_TX_TONE),
            squelch: find(CH_SQUELCH),
            power: find(CH_POWER),
            rx_only: find(CH_RX_ONLY),
            zone_skip: find(CH_ZONE_SKIP),
            all_skip: find(CH_ALL_SKIP),
            tot: find(CH_TOT),
        })
    }
}

/// The canonical spelling of a Channels.csv column, if the CPS writes it.
fn canonical_channel_column(name: &str) -> Option<&'static str> {
    CHANNEL_COLUMNS
        .iter()
        .copied()
        .find(|c| csv_util::same_name(c, name))
}

fn is_channel_column(name: &str) -> bool {
    canonical_channel_column(name).is_some()
}

fn parse_channels(
    table: &Table,
    references: &References,
    names: &mut NameTable,
    diags: &mut Diagnostics,
) -> Vec<Channel> {
    let Some(cols) = ChannelColumns::locate(table, diags) else {
        return Vec::new();
    };
    let mut ids = IdAllocator::new();
    let mut channels = Vec::new();
    for record in &table.records {
        if let Some(channel) =
            parse_channel(table, &cols, record, references, &mut ids, names, diags)
        {
            channels.push(channel);
        }
    }
    channels
}

/// Reads one row of Channels.csv. A row without a usable name, type, or frequency is skipped
/// (never guess a frequency); any other bad value is replaced by a default and reported.
fn parse_channel(
    table: &Table,
    cols: &ChannelColumns,
    record: &Record,
    references: &References,
    ids: &mut IdAllocator,
    names: &mut NameTable,
    diags: &mut Diagnostics,
) -> Option<Channel> {
    let mut row = RowReader::new(table, record.line, ItemKind::Channel, diags);
    let cell = |index: Option<usize>| index.map(|i| record.field(i));

    // Part 1: the fields without which the row is meaningless.
    let name = record.field(cols.name).to_string();
    row.name = name.clone();
    if name.trim().is_empty() {
        row.skip(
            CH_NAME,
            "the channel has no name",
            "Give the channel a name in the CPS.",
        );
        return None;
    }
    let raw_type = record.field(cols.kind);
    let digital = match parse_channel_type(raw_type) {
        Ok(d) => d,
        Err(problem) => {
            row.skip(
                CH_TYPE,
                &problem,
                "Channel Type must be Analogue or Digital (OpenGD77 has no other modes).",
            );
            return None;
        }
    };
    let mut frequencies = [Frequency::default(); 2];
    for (slot, (column, index)) in frequencies
        .iter_mut()
        .zip([(CH_RX, cols.rx), (CH_TX, cols.tx)])
    {
        let raw = record.field(index);
        match parse_frequency(&row.number_text(raw)) {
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
    row.id = Some(ids.allocate(&name, "ch"));

    // Part 2: everything else has a safe fallback.
    let (power, user_set_power) = match cell(cols.power) {
        None => (Power::Default, false),
        Some(raw) => match parse_power(raw) {
            Ok(PowerCell::Master) => (Power::Default, false),
            Ok(PowerCell::Level(mw)) => (Power::Milliwatts(mw), false),
            Ok(PowerCell::UserSet) => {
                // No known wattage: treat as the radio's default for other formats, keep the
                // token for OpenGD77 output, and say so.
                let d = row
                    .diag(
                        Code::UnsupportedFeature,
                        CH_POWER,
                        format!(
                            "{CH_POWER} {POWER_USER_SET} is a power level set in the radio, with an unknown wattage; \
                             it is treated as the default power when converting to other radios"
                        ),
                    )
                    .help("Choose one of P1-P9 in the CPS if you want a fixed power in the converted codeplug.");
                row.diags.push(d);
                (Power::Default, true)
            }
            Err(problem) => (
                row.soft(
                    CH_POWER,
                    raw,
                    Err(problem),
                    Power::Default,
                    "Master (the radio's own power setting)",
                    "Power is Master, P1 to P9, or -W+.",
                ),
                false,
            ),
        },
    };
    let rx_only = match cell(cols.rx_only) {
        None => false,
        // If the flag is unreadable, the safe choice is not to transmit.
        Some(raw) => row.soft(
            CH_RX_ONLY,
            raw,
            parse_yes_no(raw),
            true,
            "Yes (receive only, to be safe)",
            "Rx Only is Yes or No.",
        ),
    };
    let skip_zone = soft_yes_no(&mut row, CH_ZONE_SKIP, cell(cols.zone_skip));
    let skip_all = soft_yes_no(&mut row, CH_ALL_SKIP, cell(cols.all_skip));
    let tx_timeout = match cell(cols.tot) {
        None => Timeout::Off,
        Some(raw) => row.soft(
            CH_TOT,
            raw,
            parse_tot(raw),
            Timeout::Default,
            "the default timeout",
            "TOT is a number of seconds (15 to 495 in steps of 15), or 0 for no timeout.",
        ),
    };

    let mode = if digital {
        let color_code = match cell(cols.colour_code) {
            None => ColorCode::default(),
            Some(raw) => row.soft(
                CH_COLOUR,
                raw,
                parse_color_code(raw),
                default_color_code(),
                "color code 1",
                "Colour Code is a number from 0 to 15.",
            ),
        };
        let timeslot = match cell(cols.timeslot) {
            None => Timeslot::One,
            Some(raw) => row.soft(
                CH_TIMESLOT,
                raw,
                parse_timeslot(raw),
                Timeslot::One,
                "timeslot 1",
                "Timeslot is 1 or 2.",
            ),
        };
        let talkgroup = reference_cell(
            &mut row,
            references.talkgroups,
            CH_CONTACT,
            cell(cols.contact),
        );
        let talkgroup_list =
            reference_cell(&mut row, references.lists, CH_TG_LIST, cell(cols.tg_list));
        Mode::Dmr(DmrSettings {
            timeslot,
            color_code,
            talkgroup,
            talkgroup_list,
            radio_id: None,
        })
    } else {
        let bandwidth = match cell(cols.bandwidth) {
            None => FmSettings::WIDE,
            Some(raw) => {
                let text = row.number_text(raw);
                row.soft(
                    CH_BANDWIDTH,
                    raw,
                    parse_bandwidth(&text),
                    FmSettings::WIDE,
                    "25 kHz (wide)",
                    "Bandwidth is 12.5 or 25 (kHz).",
                )
            }
        };
        let squelch = match cell(cols.squelch) {
            None => Squelch::Default,
            Some(raw) => row.soft(
                CH_SQUELCH,
                raw,
                parse_squelch(raw),
                Squelch::Default,
                "Disabled (the radio's own squelch setting)",
                "Squelch is Disabled, Open, Closed, or a percentage such as 15%.",
            ),
        };
        let rx_tone = tone_cell(&mut row, CH_RX_TONE, cell(cols.rx_tone));
        let tx_tone = tone_cell(&mut row, CH_TX_TONE, cell(cols.tx_tone));
        Mode::Fm(FmSettings {
            bandwidth,
            squelch,
            rx_tone,
            tx_tone,
        })
    };

    let mut values = channel_extras(table, record, digital);
    if user_set_power {
        values.insert(EXTRA_POWER.to_string(), POWER_USER_SET.to_string());
    }
    names.add(&name, &mut row);
    let id = row.id.clone()?;
    Some(Channel {
        id,
        name,
        rx_frequency,
        tx_frequency,
        rx_only,
        power,
        tx_timeout,
        tx_permit: Default::default(),
        scan: ChannelScan {
            skip_zone,
            skip_all,
            scan_list: None,
        },
        mode,
        provenance: provenance(&row),
        extras: own_extras(values),
    })
}

/// A `Yes`/`No` column whose bad values mean "No" (used where "No" is the safe reading).
fn soft_yes_no(row: &mut RowReader, column: &str, raw: Option<&str>) -> bool {
    match raw {
        None => false,
        Some(raw) => row.soft(
            column,
            raw,
            parse_yes_no(raw),
            false,
            "No",
            &format!("{column} is Yes or No."),
        ),
    }
}

/// A `Contact` or `TG List` cell: `None`/empty means no reference, otherwise a name to resolve.
fn reference_cell(
    row: &mut RowReader,
    names: &NameTable,
    column: &str,
    raw: Option<&str>,
) -> Option<Id> {
    let value = raw?;
    if value.is_empty() || value.eq_ignore_ascii_case("None") {
        return None;
    }
    row.resolve(names, column, value)
}

fn tone_cell(row: &mut RowReader, column: &str, raw: Option<&str>) -> Option<Tone> {
    let raw = raw?;
    let text = row.number_text(raw);
    row.soft(
        column,
        raw,
        parse_tone(&text),
        None,
        "no tone",
        "Tones are None, a CTCSS frequency such as 100.0, or a DCS code such as D023N.",
    )
}

fn default_color_code() -> ColorCode {
    // 1 is the CPS default for a new digital channel (docs/radios/opengd77_rt3s.md).
    ColorCode::new(1).unwrap_or_default()
}

/// The columns this driver does not model, for the extras: known ones only when they differ from
/// what the CPS writes by default (so the extras stay small), unknown ones when not empty.
fn channel_extras(table: &Table, record: &Record, digital: bool) -> BTreeMap<String, String> {
    let mut values = BTreeMap::new();
    for (i, header) in table.header().iter().enumerate() {
        let value = record.field(i);
        match canonical_channel_column(header) {
            Some(column) => {
                if let Some((_, analog, digital_default)) = CHANNEL_EXTRA_DEFAULTS
                    .iter()
                    .find(|(name, _, _)| *name == column)
                {
                    let default = if digital { digital_default } else { analog };
                    if value != *default {
                        values.insert(column.to_string(), value.to_string());
                    }
                }
            }
            None if !header.trim().is_empty() && !value.is_empty() => {
                values.insert(header.trim().to_string(), value.to_string());
            }
            None => {}
        }
    }
    values
}

// --- value parsers (CPS text -> model). Err carries a sentence about what is wrong -----------

fn parse_channel_type(text: &str) -> Result<bool, String> {
    let t = text.trim();
    if t.eq_ignore_ascii_case("Analogue") || t.eq_ignore_ascii_case("Analog") {
        Ok(false)
    } else if t.eq_ignore_ascii_case("Digital") {
        Ok(true)
    } else {
        Err(format!("{CH_TYPE} \"{t}\" is not Analogue or Digital"))
    }
}

fn parse_frequency(text: &str) -> Result<Frequency, String> {
    let f = Frequency::parse_mhz(text).map_err(|e| e.0)?;
    if f.hz() == 0 {
        return Err("frequency must be greater than zero".to_string());
    }
    Ok(f)
}

fn parse_bandwidth(text: &str) -> Result<Frequency, String> {
    match Frequency::parse_khz(text) {
        Ok(f) if f == FmSettings::NARROW || f == FmSettings::WIDE => Ok(f),
        _ => Err(format!("\"{}\" is not 12.5 or 25 kHz", text.trim())),
    }
}

fn parse_color_code(text: &str) -> Result<ColorCode, String> {
    let t = text.trim();
    let value: u8 = t
        .parse()
        .map_err(|_| format!("\"{t}\" is not a color code (0-15)"))?;
    ColorCode::new(value).map_err(|e| e.0)
}

fn parse_timeslot(text: &str) -> Result<Timeslot, String> {
    let t = text.trim();
    match t {
        "1" => Ok(Timeslot::One),
        "2" => Ok(Timeslot::Two),
        _ => Err(format!("\"{t}\" is not timeslot 1 or 2")),
    }
}

fn parse_yes_no(text: &str) -> Result<bool, String> {
    let t = text.trim();
    if t.eq_ignore_ascii_case("Yes") {
        Ok(true)
    } else if t.eq_ignore_ascii_case("No") {
        Ok(false)
    } else {
        Err(format!("\"{t}\" is not Yes or No"))
    }
}

fn parse_tot(text: &str) -> Result<Timeout, String> {
    let t = text.trim();
    let seconds: u32 = t
        .parse()
        .map_err(|_| format!("\"{t}\" is not a number of seconds"))?;
    Ok(if seconds == 0 {
        Timeout::Off
    } else {
        Timeout::Seconds(seconds)
    })
}

/// `None`/`Off` is no tone; `D023N`/`D754I` a DCS code; anything else must be a CTCSS frequency.
fn parse_tone(text: &str) -> Result<Option<Tone>, String> {
    let t = text.trim();
    if t.eq_ignore_ascii_case("None") || t.eq_ignore_ascii_case("Off") {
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

/// `Disabled` is the radio's global squelch setting, not "no squelch".
fn parse_squelch(text: &str) -> Result<Squelch, String> {
    let t = text.trim();
    if t.eq_ignore_ascii_case("Disabled") {
        Ok(Squelch::Default)
    } else if t.eq_ignore_ascii_case("Open") {
        Ok(Squelch::Percent(0))
    } else if t.eq_ignore_ascii_case("Closed") {
        Ok(Squelch::Percent(100))
    } else if let Some(number) = t.strip_suffix('%') {
        match number.trim().parse::<u8>() {
            Ok(p) if p <= 100 => Ok(Squelch::Percent(p)),
            _ => Err(format!("\"{t}\" is not a percentage from 0% to 100%")),
        }
    } else {
        Err(format!(
            "\"{t}\" is not Disabled, Open, Closed or a percentage"
        ))
    }
}

/// What a `Power` cell says.
enum PowerCell {
    /// `Master`: the radio's global power setting.
    Master,
    /// `P1`..`P9`, in milliwatts.
    Level(u32),
    /// `-W+`: a user-defined level of unknown wattage.
    UserSet,
}

fn parse_power(text: &str) -> Result<PowerCell, String> {
    let t = text.trim();
    if t.eq_ignore_ascii_case("Master") {
        return Ok(PowerCell::Master);
    }
    if t == POWER_USER_SET {
        return Ok(PowerCell::UserSet);
    }
    let level = t
        .strip_prefix(['P', 'p'])
        .and_then(|n| n.parse::<usize>().ok())
        .filter(|n| *n >= 1)
        .and_then(|n| POWER_LEVELS.get(n - 1));
    match level {
        Some(mw) => Ok(PowerCell::Level(*mw)),
        None => Err(format!(
            "\"{t}\" is not Master, P1 to P9 or {POWER_USER_SET}"
        )),
    }
}

// =============================================================================================
// Writing
// =============================================================================================

/// How many names an aggregated message lists before saying "and N more".
const MAX_LISTED: usize = 8;

fn generate_package(codeplug: &Codeplug, diags: &mut Diagnostics) -> FileSet {
    let model_names = codeplug.names();

    // 1. Decide which items are written, and under which names. Names are the references between
    //    the files, so they are fitted (length, encoding, uniqueness) before anything is written.
    //    Order matters: channels refer to contacts and lists, zones to channels.
    let talkgroups = plan_talkgroups(codeplug, diags);
    let tg_lists = plan_groups(
        ItemKind::TalkgroupList,
        codeplug
            .talkgroup_lists
            .iter()
            .map(|l| GroupSpec {
                id: &l.id,
                name: &l.name,
                members: &l.talkgroups,
                extras: &l.extras,
            })
            .collect(),
        &GroupRules {
            max_groups: MAX_TG_LISTS,
            max_name: MAX_TG_LIST_NAME,
            unique_names: true,
            max_members: MAX_CONTACTS_PER_TG_LIST,
            member_kind: ItemKind::Talkgroup,
        },
        &talkgroups.names,
        &model_names,
        diags,
    );
    let channels = plan_channels(codeplug, diags);
    let zones = plan_groups(
        ItemKind::Zone,
        codeplug
            .zones
            .iter()
            .map(|z| GroupSpec {
                id: &z.id,
                name: &z.name,
                members: &z.channels,
                extras: &z.extras,
            })
            .collect(),
        &GroupRules {
            max_groups: MAX_ZONES,
            max_name: MAX_ZONE_NAME,
            // Nothing refers to a zone by name, so a duplicate zone name is left alone.
            unique_names: false,
            max_members: MAX_CHANNELS_PER_ZONE,
            member_kind: ItemKind::Channel,
        },
        &channels.names,
        &model_names,
        diags,
    );
    report_unsupported_data(codeplug, diags);

    // 2. Render the files. All six are always written, even when empty, as the CPS does.
    let list_names: HashMap<Id, String> = tg_lists
        .iter()
        .map(|g| (g.id.clone(), g.name.clone()))
        .collect();
    let references = OutputNames {
        talkgroups: &talkgroups.names,
        lists: &list_names,
        model: &model_names,
    };

    let mut files = FileSet::new();
    let mut add = |name: &str, table: OutputTable, diags: &mut Diagnostics| {
        files.put(name, render(name, &table, diags));
    };
    add(
        CHANNELS_CSV,
        channel_table(&channels, &references, diags),
        diags,
    );
    add(CONTACTS_CSV, contact_table(&talkgroups), diags);
    add(
        TG_LISTS_CSV,
        group_table(
            TG_LIST_NAME,
            TG_LIST_MEMBER,
            MAX_CONTACTS_PER_TG_LIST,
            &tg_lists,
        ),
        diags,
    );
    add(
        ZONES_CSV,
        group_table(ZONE_NAME, ZONE_MEMBER, MAX_CHANNELS_PER_ZONE, &zones),
        diags,
    );
    add(
        APRS_CSV,
        kept_rows_table(codeplug, APRS_CSV, &APRS_COLUMNS),
        diags,
    );
    add(
        DTMF_CSV,
        kept_rows_table(codeplug, DTMF_CSV, &DTMF_COLUMNS),
        diags,
    );
    files
}

/// A file ready to be written: header and rows of cells.
struct OutputTable {
    header: Vec<String>,
    rows: Vec<Vec<String>>,
    /// Lines already in CSV form (rows kept from an import of APRS.csv / DTMF.csv), written
    /// after `rows` as they are.
    kept_lines: Vec<String>,
}

/// Joins the table into text with the CPS's line ending and encodes it. The only place that
/// turns text into bytes, so the encoding and line ending are decided once.
fn render(file: &str, table: &OutputTable, diags: &mut Diagnostics) -> Vec<u8> {
    let eol = LINE_ENDING.as_str();
    let mut text = csv_util::format_record(&table.header, ',');
    text.push_str(eol);
    for row in &table.rows {
        text.push_str(&csv_util::format_record(row, ','));
        text.push_str(eol);
    }
    for line in &table.kept_lines {
        text.push_str(line);
        text.push_str(eol);
    }
    let output = OutputEncoding {
        encoding: ENCODING,
        bom: false,
    };
    text::encode(file, &text, output, diags)
}

// --- planning: what is written, and under which names ----------------------------------------

/// Items that will be written, in order, each with its final name; plus the same names by id.
struct Planned<'a, T> {
    items: Vec<(&'a T, String)>,
    names: HashMap<Id, String>,
}

/// Splits a list at `max` items: the part that fits, and the rest.
fn split_at_limit<T>(items: &[T], max: usize) -> (&[T], &[T]) {
    items.split_at_checked(max).unwrap_or((items, &[]))
}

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

/// Reports items left out because the radio holds at most `max` of them (one diagnostic naming
/// the first few; REQUIREMENTS R-CONV-05).
fn report_over_limit(kind: ItemKind, dropped: Vec<String>, max: usize, diags: &mut Diagnostics) {
    if dropped.is_empty() {
        return;
    }
    let noun = kind.noun();
    diags.push(
        Diagnostic::new(
            Code::ItemDropped,
            format!(
                "OpenGD77 holds at most {max} {noun}s; the last {} were left out: {}",
                dropped.len(),
                list_some(&dropped)
            ),
        )
        .help(format!(
            "Remove {noun}s you do not need, or split the codeplug into several. The first {max} (in list order) were written."
        )),
    );
}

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

/// Makes names fit the target: control characters replaced, empty names filled in, characters
/// the encoding cannot hold replaced, cut to `max_len` characters, and (if `unique`) made unique
/// ignoring case, because the CPS refers to items by name. Each change is reported.
fn fit_names(
    kind: ItemKind,
    items: &[(&Id, &str)],
    max_len: usize,
    unique: bool,
    diags: &mut Diagnostics,
) -> Vec<String> {
    let noun = kind.noun();
    let mut used: HashMap<String, ()> = HashMap::new();
    let mut result = Vec::with_capacity(items.len());
    for (position, (id, original)) in items.iter().enumerate() {
        let mut name: String = original
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        if name != *original {
            diags.push(name_diag(
                Code::NameRenamed,
                kind,
                id,
                original,
                format!("The {noun} name contains line breaks or control characters, which a CSV file cannot hold; they were replaced with spaces"),
                &name,
            ));
        }
        if name.trim().is_empty() {
            let fallback = format!("{} {}", capitalize(noun), position + 1);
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
                    format!("The {noun} name has characters the OpenGD77 CSV cannot store ({ENCODING}); they were replaced"),
                    &fitted,
                )
                .help("Use plain letters and digits if you want the name kept exactly."),
            );
            name = fitted;
        }
        if name.chars().count() > max_len {
            let short: String = name.chars().take(max_len).collect();
            diags.push(
                name_diag(
                    Code::NameTruncated,
                    kind,
                    id,
                    original,
                    format!("The {noun} name is longer than the {max_len} characters OpenGD77 allows; it was shortened"),
                    &short,
                )
                .help(format!("Give the {noun} a shorter name to choose the wording yourself.")),
            );
            name = short;
        }
        // "None" in a Contact / TG List cell means "no reference", so a contact or TG list with
        // that name could never be referred to.
        if reserves_none(kind) && name.trim().eq_ignore_ascii_case("none") {
            let mut taken = used.clone();
            taken.insert("none".to_string(), ());
            let renamed = make_unique(&name, max_len, &taken);
            diags.push(
                name_diag(
                    Code::NameRenamed,
                    kind,
                    id,
                    original,
                    format!("In the OpenGD77 CSV \"None\" means \"no {noun}\", so a {noun} cannot have that name; it was renamed"),
                    &renamed,
                )
                .help("Rename it to choose the wording yourself."),
            );
            name = renamed;
        }
        if unique && used.contains_key(&name.to_lowercase()) {
            let renamed = make_unique(&name, max_len, &used);
            diags.push(
                name_diag(
                    Code::NameRenamed,
                    kind,
                    id,
                    original,
                    format!("Another {noun} already has the name \"{name}\" (capitals are ignored); a number was added so that references stay unambiguous"),
                    &renamed,
                )
                .help("Rename one of them to choose the wording yourself."),
            );
            name = renamed;
        }
        if unique {
            used.insert(name.to_lowercase(), ());
        }
        result.push(name);
    }
    result
}

/// Contacts and TG lists are referred to from a channel's `Contact` / `TG List` cell, where
/// `None` means "no reference".
fn reserves_none(kind: ItemKind) -> bool {
    matches!(kind, ItemKind::Talkgroup | ItemKind::TalkgroupList)
}

/// `name` with " 2", " 3", ... appended (the name is cut to make room) until it is unused.
fn make_unique(name: &str, max_len: usize, used: &HashMap<String, ()>) -> String {
    for n in 2u32.. {
        let suffix = format!(" {n}");
        let room = max_len.saturating_sub(suffix.chars().count());
        let candidate: String = name.chars().take(room).chain(suffix.chars()).collect();
        if !used.contains_key(&candidate.to_lowercase()) {
            return candidate;
        }
    }
    name.to_string()
}

fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn plan_talkgroups<'a>(codeplug: &'a Codeplug, diags: &mut Diagnostics) -> Planned<'a, Talkgroup> {
    let (kept, dropped) = split_at_limit(&codeplug.talkgroups, MAX_CONTACTS);
    report_over_limit(
        ItemKind::Talkgroup,
        dropped.iter().map(|t| t.name.clone()).collect(),
        MAX_CONTACTS,
        diags,
    );
    let inputs: Vec<(&Id, &str)> = kept.iter().map(|t| (&t.id, t.name.as_str())).collect();
    let fitted = fit_names(ItemKind::Talkgroup, &inputs, MAX_CONTACT_NAME, true, diags);
    let names = kept
        .iter()
        .zip(&fitted)
        .map(|(t, name)| (t.id.clone(), name.clone()))
        .collect();
    Planned {
        items: kept.iter().zip(fitted).collect(),
        names,
    }
}

fn in_frequency_range(frequency: Frequency) -> bool {
    FREQUENCY_RANGES
        .iter()
        .any(|(low, high)| frequency >= *low && frequency <= *high)
}

fn frequency_ranges_text() -> String {
    let ranges: Vec<String> = FREQUENCY_RANGES
        .iter()
        .map(|(low, high)| format!("{}-{}", low.format_mhz(0), high))
        .collect();
    ranges.join(" and ")
}

/// What is wrong with a channel's frequencies, if anything. A receive-only channel's TX frequency
/// is not used, so only its RX frequency has to be valid.
fn frequency_problem(channel: &Channel) -> Option<String> {
    if !in_frequency_range(channel.rx_frequency) {
        return Some(format!("its receive frequency is {}", channel.rx_frequency));
    }
    if !channel.rx_only && !in_frequency_range(channel.tx_frequency) {
        return Some(format!(
            "its transmit frequency is {}",
            channel.tx_frequency
        ));
    }
    None
}

fn plan_channels<'a>(codeplug: &'a Codeplug, diags: &mut Diagnostics) -> Planned<'a, Channel> {
    // OpenGD77 has no AM: such channels cannot be written at all.
    let mut writable: Vec<&Channel> = Vec::new();
    for channel in &codeplug.channels {
        if matches!(channel.mode, Mode::Am(_)) {
            diags.push(
                Diagnostic::new(
                    Code::ItemDropped,
                    format!(
                        "Channel \"{}\" is an AM channel; the OpenGD77 CPS only has FM and DMR channels, so it was left out",
                        channel.name
                    ),
                )
                .file(CHANNELS_CSV)
                .item(ItemKind::Channel, channel.id.as_str(), &channel.name)
                .help("Keep AM channels in a codeplug for a radio that supports AM."),
            );
        } else if let Some(problem) = frequency_problem(channel) {
            diags.push(
                Diagnostic::new(
                    Code::ItemDropped,
                    format!(
                        "Channel \"{}\" was left out: {problem}, which is outside the {} that OpenGD77 radios can use",
                        channel.name,
                        frequency_ranges_text()
                    ),
                )
                .file(CHANNELS_CSV)
                .item(ItemKind::Channel, channel.id.as_str(), &channel.name)
                .help("OpenGD77 radios cover VHF and UHF only. Check the frequency in the source codeplug."),
            );
        } else {
            writable.push(channel);
        }
    }
    let (kept, dropped) = split_at_limit(&writable, MAX_CHANNELS);
    report_over_limit(
        ItemKind::Channel,
        dropped.iter().map(|c| c.name.clone()).collect(),
        MAX_CHANNELS,
        diags,
    );
    let inputs: Vec<(&Id, &str)> = kept.iter().map(|c| (&c.id, c.name.as_str())).collect();
    let fitted = fit_names(ItemKind::Channel, &inputs, MAX_CHANNEL_NAME, true, diags);
    let names = kept
        .iter()
        .zip(&fitted)
        .map(|(c, name)| (c.id.clone(), name.clone()))
        .collect();
    Planned {
        items: kept.iter().copied().zip(fitted).collect(),
        names,
    }
}

/// What a zone or TG list is made of, as far as writing it is concerned.
struct GroupSpec<'a> {
    id: &'a Id,
    name: &'a str,
    members: &'a [Id],
    extras: &'a Extras,
}

/// Limits and naming rules of one kind of group.
struct GroupRules {
    max_groups: usize,
    max_name: usize,
    unique_names: bool,
    max_members: usize,
    member_kind: ItemKind,
}

/// A zone or TG list ready to be written: final name and the final names of its members.
struct Group<'a> {
    id: &'a Id,
    name: String,
    members: Vec<String>,
    extras: &'a Extras,
}

/// Plans zones or TG lists: keeps the first `max_groups`, fits names, and replaces member ids
/// by the members' output names, leaving out (and reporting) members that were not written or
/// that exceed the list size.
fn plan_groups<'a>(
    kind: ItemKind,
    specs: Vec<GroupSpec<'a>>,
    rules: &GroupRules,
    member_names: &HashMap<Id, String>,
    model_names: &crate::model::NameIndex,
    diags: &mut Diagnostics,
) -> Vec<Group<'a>> {
    let (kept, dropped) = split_at_limit(&specs, rules.max_groups);
    report_over_limit(
        kind,
        dropped.iter().map(|g| g.name.to_string()).collect(),
        rules.max_groups,
        diags,
    );
    let inputs: Vec<(&Id, &str)> = kept.iter().map(|g| (g.id, g.name)).collect();
    let fitted = fit_names(kind, &inputs, rules.max_name, rules.unique_names, diags);

    let member_noun = rules.member_kind.noun();
    let mut groups = Vec::new();
    for (spec, name) in kept.iter().zip(fitted) {
        let mut members: Vec<String> = Vec::new();
        let mut missing: Vec<String> = Vec::new();
        let mut overflow: Vec<String> = Vec::new();
        for member in spec.members {
            match member_names.get(member) {
                None => missing.push(
                    model_names
                        .name(rules.member_kind, member)
                        .unwrap_or(member.as_str())
                        .to_string(),
                ),
                Some(_) if members.len() >= rules.max_members => overflow.push(
                    model_names
                        .name(rules.member_kind, member)
                        .unwrap_or(member.as_str())
                        .to_string(),
                ),
                Some(member_name) => members.push(member_name.clone()),
            }
        }
        if !missing.is_empty() {
            diags.push(
                Diagnostic::new(
                    Code::ReferenceDropped,
                    format!(
                        "{} {member_noun}(s) were removed from the {} \"{}\" because they are not in the output: {}",
                        missing.len(),
                        kind.noun(),
                        spec.name,
                        list_some(&missing)
                    ),
                )
                .item(kind, spec.id.as_str(), spec.name)
                .help("They were left out of the output (see the other messages) or do not exist."),
            );
        }
        if !overflow.is_empty() {
            diags.push(
                Diagnostic::new(
                    Code::ReferenceDropped,
                    format!(
                        "The {} \"{}\" can hold {} {member_noun}s; the last {} were removed from it: {}",
                        kind.noun(),
                        spec.name,
                        rules.max_members,
                        overflow.len(),
                        list_some(&overflow)
                    ),
                )
                .item(kind, spec.id.as_str(), spec.name)
                .help(format!(
                    "Split the {} into several, or remove {member_noun}s from it.",
                    kind.noun()
                )),
            );
        }
        groups.push(Group {
            id: spec.id,
            name,
            members,
            extras: spec.extras,
        });
    }
    groups
}

/// Data the CSV files have no place for, reported once each (information, not a warning, since
/// nothing that affects transmitting is lost).
fn report_unsupported_data(codeplug: &Codeplug, diags: &mut Diagnostics) {
    let scan_list_refs = codeplug
        .channels
        .iter()
        .filter(|c| c.scan.scan_list.is_some())
        .count();
    if !codeplug.scan_lists.is_empty() || scan_list_refs > 0 {
        diags.push(
            Diagnostic::new(
                Code::DataNotWritten,
                format!(
                    "The OpenGD77 CSV format has no scan lists; {} scan list(s) and {scan_list_refs} channel setting(s) that use them were not written",
                    codeplug.scan_lists.len()
                ),
            )
            .help("Set up scanning in the OpenGD77 CPS or on the radio (zones and the Zone Skip / All Skip flags are written)."),
        );
    }
    if !codeplug.radio_ids.is_empty() {
        diags.push(
            Diagnostic::new(
                Code::DataNotWritten,
                format!(
                    "The OpenGD77 CSV format has no list of radio IDs; {} radio ID(s) were not written",
                    codeplug.radio_ids.len()
                ),
            )
            .help("Set your DMR ID in the OpenGD77 CPS (Settings) after importing."),
        );
    }
    let per_channel_ids = codeplug
        .channels
        .iter()
        .filter(|c| matches!(&c.mode, Mode::Dmr(d) if d.radio_id.is_some()))
        .count();
    if per_channel_ids > 0 {
        diags.push(
            Diagnostic::new(
                Code::DataNotWritten,
                format!(
                    "{per_channel_ids} DMR channel(s) use their own radio ID; the DMR ID column is written as None, so they use the radio's ID"
                ),
            )
            .help("Set the DMR ID per channel in the OpenGD77 CPS if you need it."),
        );
    }
    let alerts = codeplug.talkgroups.iter().filter(|t| t.alert).count();
    if alerts > 0 {
        diags.push(Diagnostic::new(
            Code::DataNotWritten,
            format!("The OpenGD77 CSV format has no alert setting for contacts; it was not written for {alerts} talkgroup(s)"),
        ));
    }
}

// --- Contacts.csv, TG_Lists.csv, Zones.csv, APRS.csv, DTMF.csv ---------------------------------

fn contact_table(talkgroups: &Planned<Talkgroup>) -> OutputTable {
    let extra_columns = extra_column_names(
        talkgroups.items.iter().map(|(t, _)| &t.extras),
        is_contact_column,
    );
    let mut header: Vec<String> = CONTACT_COLUMNS.iter().map(|c| c.to_string()).collect();
    header.extend(extra_columns.iter().cloned());
    let rows = talkgroups
        .items
        .iter()
        .map(|(talkgroup, name)| {
            let call_type = match talkgroup.call_type {
                CallType::Group => "Group",
                CallType::Private => "Private",
                CallType::AllCall => "AllCall",
            };
            let ts_override = extra(&talkgroup.extras, CONTACT_TS_OVERRIDE)
                .unwrap_or(CONTACT_TS_OVERRIDE_DEFAULT);
            let mut row = vec![
                name.clone(),
                talkgroup.number.value().to_string(),
                call_type.to_string(),
                ts_override.to_string(),
            ];
            push_extra_cells(&mut row, &talkgroup.extras, &extra_columns);
            row
        })
        .collect();
    OutputTable {
        header,
        rows,
        kept_lines: Vec::new(),
    }
}

/// TG_Lists.csv and Zones.csv: a name, then members, always padded to the full column count.
fn group_table(
    name_column: &str,
    member_prefix: &str,
    member_slots: usize,
    groups: &[Group],
) -> OutputTable {
    let is_known: fn(&str) -> bool = if member_prefix == TG_LIST_MEMBER {
        is_tg_list_column
    } else {
        is_zone_column
    };
    let extra_columns = extra_column_names(groups.iter().map(|g| g.extras), is_known);
    let mut header = vec![name_column.to_string()];
    header.extend((1..=member_slots).map(|n| format!("{member_prefix}{n}")));
    header.extend(extra_columns.iter().cloned());
    let rows = groups
        .iter()
        .map(|group| {
            let mut row = vec![group.name.clone()];
            row.extend(group.members.iter().cloned());
            row.resize(member_slots + 1, String::new());
            push_extra_cells(&mut row, group.extras, &extra_columns);
            row
        })
        .collect();
    OutputTable {
        header,
        rows,
        kept_lines: Vec::new(),
    }
}

/// APRS.csv / DTMF.csv: the header, plus the rows kept from a previous OpenGD77 import.
fn kept_rows_table(codeplug: &Codeplug, file: &str, columns: &[&str]) -> OutputTable {
    let kept_lines = extra(&codeplug.extras, file)
        .map(|text| {
            text.lines()
                .filter(|l| !l.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    OutputTable {
        header: columns.iter().map(|c| c.to_string()).collect(),
        rows: Vec::new(),
        kept_lines,
    }
}

/// Names of extras (columns plungle does not know) used by any of `all_extras`, which become
/// extra columns at the end of the file. Sorted, so output is stable.
fn extra_column_names<'a>(
    all_extras: impl Iterator<Item = &'a Extras>,
    is_known: fn(&str) -> bool,
) -> Vec<String> {
    let mut names = BTreeSet::new();
    for extras in all_extras {
        if let Some(own) = extras.get(DRIVER_ID) {
            names.extend(own.keys().filter(|k| !is_known(k)).cloned());
        }
    }
    names.into_iter().collect()
}

fn push_extra_cells(row: &mut Vec<String>, extras: &Extras, columns: &[String]) {
    for column in columns {
        row.push(extra(extras, column).unwrap_or_default().to_string());
    }
}

// --- Channels.csv ----------------------------------------------------------------------------

/// Output names of the things a channel refers to.
struct OutputNames<'a> {
    talkgroups: &'a HashMap<Id, String>,
    lists: &'a HashMap<Id, String>,
    model: &'a crate::model::NameIndex,
}

fn channel_table(
    channels: &Planned<Channel>,
    references: &OutputNames,
    diags: &mut Diagnostics,
) -> OutputTable {
    let extra_columns = extra_column_names(
        channels.items.iter().map(|(c, _)| &c.extras),
        is_channel_column,
    );
    let mut header: Vec<String> = CHANNEL_COLUMNS.iter().map(|c| c.to_string()).collect();
    header.extend(extra_columns.iter().cloned());
    let mut rows = Vec::new();
    for (position, (channel, name)) in channels.items.iter().enumerate() {
        let mut cells = channel_cells(channel, name, position + 1, references, diags);
        let mut row: Vec<String> = CHANNEL_COLUMNS
            .iter()
            .map(|column| cells.remove(column).unwrap_or_default())
            .collect();
        push_extra_cells(&mut row, &channel.extras, &extra_columns);
        rows.push(row);
    }
    // One note for all channels whose timeout is "the radio's default": OpenGD77's is none.
    let default_timeouts = channels
        .items
        .iter()
        .filter(|(c, _)| c.tx_timeout == Timeout::Default)
        .count();
    if default_timeouts > 0 {
        diags.push(
            Diagnostic::new(
                Code::DefaultApplied,
                format!(
                    "{default_timeouts} channel(s) have no transmit timeout setting; the OpenGD77 default of 0 (no timeout) was written"
                ),
            )
            .file(CHANNELS_CSV)
            .column(CH_TOT)
            .help("Set a timeout in the source codeplug if you want the radio to stop long transmissions."),
        );
    }
    OutputTable {
        header,
        rows,
        kept_lines: Vec::new(),
    }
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

/// All cells of one Channels.csv row, by column name.
fn channel_cells(
    channel: &Channel,
    name: &str,
    number: usize,
    references: &OutputNames,
    diags: &mut Diagnostics,
) -> HashMap<&'static str, String> {
    let mut cells: HashMap<&'static str, String> = HashMap::new();
    let digital = matches!(channel.mode, Mode::Dmr(_));

    cells.insert(CH_NUMBER, number.to_string());
    cells.insert(CH_NAME, name.to_string());
    cells.insert(
        CH_TYPE,
        if digital { "Digital" } else { "Analogue" }.to_string(),
    );
    cells.insert(
        CH_RX,
        frequency_cell(channel, CH_RX, "rx_frequency", channel.rx_frequency, diags),
    );
    // A receive-only channel's TX frequency is never used; if it is not a valid one (other CPSs
    // may leave it at 0), the RX frequency is written there.
    let tx_frequency = if channel.rx_only && !in_frequency_range(channel.tx_frequency) {
        diags.push(changed(
            channel,
            CH_TX,
            "tx_frequency",
            "This receive-only channel has no usable transmit frequency; the receive frequency is written instead".to_string(),
            &channel.tx_frequency.to_string(),
            &channel.rx_frequency.to_string(),
        ));
        channel.rx_frequency
    } else {
        channel.tx_frequency
    };
    cells.insert(
        CH_TX,
        frequency_cell(channel, CH_TX, "tx_frequency", tx_frequency, diags),
    );
    cells.insert(CH_POWER, power_cell(channel, diags));
    cells.insert(CH_RX_ONLY, yes_no(channel.rx_only));
    cells.insert(CH_ZONE_SKIP, yes_no(channel.scan.skip_zone));
    cells.insert(CH_ALL_SKIP, yes_no(channel.scan.skip_all));
    cells.insert(CH_TOT, tot_cell(channel, diags));

    if channel.tx_permit != TxPermit::Always {
        diags.push(
            Diagnostic::new(
                Code::ValueChanged,
                "The OpenGD77 CSV has no TX permit / busy lock setting; the channel will transmit whenever you press PTT".to_string(),
            )
            .file(CHANNELS_CSV)
            .item(ItemKind::Channel, channel.id.as_str(), &channel.name)
            .field("tx_permit")
            .change(permit_words(channel.tx_permit), permit_words(TxPermit::Always))
            .help("Check the channel on the radio before transmitting."),
        );
    }

    match &channel.mode {
        Mode::Fm(fm) => {
            cells.insert(CH_BANDWIDTH, bandwidth_cell(channel, fm.bandwidth, diags));
            cells.insert(CH_RX_TONE, tone_text(fm.rx_tone));
            cells.insert(CH_TX_TONE, tone_text(fm.tx_tone));
            cells.insert(CH_SQUELCH, squelch_cell(channel, fm.squelch, diags));
        }
        Mode::Dmr(dmr) => {
            cells.insert(CH_COLOUR, dmr.color_code.value().to_string());
            cells.insert(CH_TIMESLOT, u8::from(dmr.timeslot).to_string());
            cells.insert(
                CH_CONTACT,
                reference_name(
                    channel,
                    "talkgroup",
                    dmr.talkgroup.as_ref(),
                    references.talkgroups,
                    references,
                    ItemKind::Talkgroup,
                    diags,
                ),
            );
            cells.insert(
                CH_TG_LIST,
                reference_name(
                    channel,
                    "talkgroup list",
                    dmr.talkgroup_list.as_ref(),
                    references.lists,
                    references,
                    ItemKind::TalkgroupList,
                    diags,
                ),
            );
        }
        // AM channels never get here (they are left out when planning).
        Mode::Am(_) => {}
    }

    // Columns without a model field: kept extras, else the CPS defaults.
    for (column, analog_default, digital_default) in CHANNEL_EXTRA_DEFAULTS {
        let default = if digital {
            digital_default
        } else {
            analog_default
        };
        let value = extra(&channel.extras, column).unwrap_or(default);
        cells.insert(column, value.to_string());
    }
    cells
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

fn yes_no(value: bool) -> String {
    if value { "Yes" } else { "No" }.to_string()
}

fn tone_text(tone: Option<Tone>) -> String {
    match tone {
        None => "None".to_string(),
        Some(Tone::Ctcss(t)) => t.format_hz(),
        Some(Tone::Dcs(c)) => c.format(),
    }
}

/// `Contact` / `TG List` cell: the output name of the referenced item, or `None`. A reference to
/// an item that is not in the output is dropped and reported.
fn reference_name(
    channel: &Channel,
    noun: &str,
    reference: Option<&Id>,
    names: &HashMap<Id, String>,
    all: &OutputNames,
    kind: ItemKind,
    diags: &mut Diagnostics,
) -> String {
    let Some(id) = reference else {
        return "None".to_string();
    };
    if let Some(name) = names.get(id) {
        return name.clone();
    }
    let target = all.model.name(kind, id).unwrap_or(id.as_str());
    diags.push(
        Diagnostic::new(
            Code::ReferenceDropped,
            format!(
                "Channel \"{}\" no longer refers to the {noun} \"{target}\" because it is not in the output",
                channel.name
            ),
        )
        .file(CHANNELS_CSV)
        .item(ItemKind::Channel, channel.id.as_str(), &channel.name)
        .change(target, "None"),
    );
    "None".to_string()
}

/// `\t146.52000`: MHz with 5 decimals behind the TAB the CPS writes (it keeps spreadsheets from
/// reformatting the number). A frequency with finer resolution than 10 Hz is rounded and reported.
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
                "{frequency} has more precision than the OpenGD77 CSV (10 Hz steps); it was rounded"
            ),
            &frequency.to_string(),
            &used.to_string(),
        ));
    }
    format!("\t{}", used.format_mhz(5))
}

/// The highest OpenGD77 level that does not exceed the requested power (REQUIREMENTS R-CONV-03);
/// below the lowest level, P1, with a warning that it is more than requested.
fn power_cell(channel: &Channel, diags: &mut Diagnostics) -> String {
    let requested = match channel.power {
        Power::Default => {
            // `-W+` has no wattage; it only survives as an extra on same-driver round trips.
            return if extra(&channel.extras, EXTRA_POWER) == Some(POWER_USER_SET) {
                POWER_USER_SET.to_string()
            } else {
                "Master".to_string()
            };
        }
        Power::Milliwatts(mw) => mw,
    };
    let best = POWER_LEVELS
        .iter()
        .enumerate()
        .rev()
        .find(|(_, level)| **level <= requested);
    let (index, level, higher_than_requested) = match best {
        Some((i, level)) => (i, *level, false),
        None => (0, POWER_LEVELS.first().copied().unwrap_or(50), true),
    };
    if level != requested {
        let token = format!("P{}", index + 1);
        let used = format!("{token} ({})", Power::Milliwatts(level));
        let message = if higher_than_requested {
            format!(
                "Power {} is below the lowest OpenGD77 level; {used} is used, which is more than requested",
                Power::Milliwatts(requested)
            )
        } else {
            format!(
                "Power {} is not an OpenGD77 level; {used}, the highest level that does not exceed it, is used",
                Power::Milliwatts(requested)
            )
        };
        diags.push(changed(
            channel,
            CH_POWER,
            "power",
            message,
            &Power::Milliwatts(requested).to_string(),
            &used,
        ));
        return token;
    }
    format!("P{}", index + 1)
}

/// 12.5 or 25 kHz. Anything else becomes the next narrower one (never wider than requested).
fn bandwidth_cell(channel: &Channel, bandwidth: Frequency, diags: &mut Diagnostics) -> String {
    let (text, used) = if bandwidth >= FmSettings::WIDE {
        ("25", FmSettings::WIDE)
    } else {
        ("12.5", FmSettings::NARROW)
    };
    if bandwidth != used {
        diags.push(changed(
            channel,
            CH_BANDWIDTH,
            "bandwidth",
            format!("OpenGD77 only has 12.5 and 25 kHz channels; {text} kHz is used"),
            &bandwidth.to_string(),
            &used.to_string(),
        ));
    }
    text.to_string()
}

/// `Disabled`, `Open`, `Closed`, or a percentage in steps of 5 (clamped to 5-95%).
fn squelch_cell(channel: &Channel, squelch: Squelch, diags: &mut Diagnostics) -> String {
    let (text, exact) = match squelch {
        Squelch::Default => ("Disabled".to_string(), true),
        Squelch::Percent(0) => ("Open".to_string(), true),
        Squelch::Percent(100) => ("Closed".to_string(), true),
        Squelch::Percent(p) if p > 100 => ("Closed".to_string(), false),
        Squelch::Percent(p) => {
            let stepped = ((u16::from(p) + 2) / 5 * 5).clamp(5, 95);
            (format!("{stepped}%"), stepped == u16::from(p))
        }
    };
    if !exact && let Squelch::Percent(p) = squelch {
        diags.push(changed(
            channel,
            CH_SQUELCH,
            "squelch",
            format!("Squelch {p}% is not a level the OpenGD77 CSV has; {text} is used"),
            &format!("{p}%"),
            &text,
        ));
    }
    text
}

/// Seconds in steps of 15 between 15 and 495, `0` for no timeout. Other values are rounded
/// *down* to a step (a shorter timeout is the safer one), except that anything under 15 s becomes
/// 15 s, because 0 would mean no timeout at all. Every change is reported. (A `Default` timeout
/// is counted by the caller, not reported here.)
fn tot_cell(channel: &Channel, diags: &mut Diagnostics) -> String {
    let seconds = match channel.tx_timeout {
        // The CPS default is no timeout (docs/radios/opengd77_rt3s.md).
        Timeout::Off | Timeout::Default | Timeout::Seconds(0) => return "0".to_string(),
        Timeout::Seconds(s) => s,
    };
    let stepped = (seconds / TOT_STEP * TOT_STEP).clamp(TOT_STEP, TOT_MAX);
    if stepped != seconds {
        let reason = if seconds < TOT_STEP {
            format!("the shortest OpenGD77 timeout is {TOT_STEP} s")
        } else if seconds > TOT_MAX {
            format!("the longest OpenGD77 timeout is {TOT_MAX} s")
        } else {
            format!(
                "OpenGD77 timeouts are in steps of {TOT_STEP} s, so the next shorter one is used"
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
    stepped.to_string()
}
