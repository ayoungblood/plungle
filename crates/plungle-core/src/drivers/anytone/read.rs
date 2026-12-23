//! Reading an Anytone CPS export into the shared model.

use std::collections::{BTreeMap, HashMap};

use super::vocab;
use super::{
    ColumnKind, Dialect, ENCODING, LIST_FILE_KEY, MAX_CHANNEL_NUMBER, TALKGROUPS_FILE_KEY,
    VFO_ROWS_KEY, directory_of, header_key, join_path, normalize_newlines, own_extras, quote_all,
};
use crate::diagnostics::{Code, Diagnostic, Diagnostics, Fatal, ItemKind, Severity};
use crate::drivers::csv_util::{self, Record, Table};
use crate::drivers::{Detection, ParseOptions};
use crate::model::{
    CallType, Channel, ChannelScan, Codeplug, DmrSettings, FmSettings, Id, IdAllocator, Mode,
    Provenance, RadioId, ScanList, Talkgroup, TalkgroupList, Zone,
};
use crate::package::{File, FileSet};
use crate::text;
use crate::values::{ColorCode, DmrNumber, Frequency, Power, Squelch, Timeout, Timeslot, Tone};

// Columns the reader looks up by name (the rest are in the dialect's tables).
const CH_NUMBER: &str = "No.";
const CH_NAME: &str = "Channel Name";
const CH_RX: &str = "Receive Frequency";
const CH_TX: &str = "Transmit Frequency";
const CH_TYPE: &str = "Channel Type";
const CH_POWER: &str = "Transmit Power";
const CH_BANDWIDTH: &str = "Band Width";
const CH_DECODE: &str = "CTCSS/DCS Decode";
const CH_ENCODE: &str = "CTCSS/DCS Encode";
const CH_CONTACT: &str = "Contact";
const CH_CALL_TYPE: &str = "Contact Call Type";
const CH_CONTACT_ID: &str = "Contact TG/DMR ID";
const CH_RADIO_ID: &str = "Radio ID";
const CH_PERMIT: &str = "Busy Lock/TX Permit";
const CH_SQUELCH_MODE: &str = "Squelch Mode";
const CH_COLOR: &str = "Color Code";
const CH_SLOT: &str = "Slot";
const CH_SCAN_LIST: &str = "Scan List";
const CH_RX_GROUP: &str = "Receive Group List";
const CH_PTT_PROHIBIT: &str = "PTT Prohibit";
/// The Alinco CPS (and so possibly a header edited to look like it) calls the same column this.
pub(super) const CH_TX_PROHIBIT: &str = "TX Prohibit";

const ZONE_NAME: &str = "Zone Name";
const ZONE_MEMBERS: &str = "Zone Channel Member";
const ZONE_MEMBERS_RX: &str = "Zone Channel Member RX Frequency";
const ZONE_MEMBERS_TX: &str = "Zone Channel Member TX Frequency";
const ZONE_A: &str = "A Channel";
const ZONE_A_RX: &str = "A Channel RX Frequency";
const ZONE_A_TX: &str = "A Channel TX Frequency";
const ZONE_B: &str = "B Channel";
const ZONE_B_RX: &str = "B Channel RX Frequency";
const ZONE_B_TX: &str = "B Channel TX Frequency";
/// Extras of a zone: the channel ids of its A and B channels, when not the first two members.
pub(super) const ZONE_A_KEY: &str = "A Channel";
pub(super) const ZONE_B_KEY: &str = "B Channel";
/// Position of the "B Channel" column, whose header the D578UV CPS leaves blank.
const ZONE_B_POSITION: usize = 8;
const ZONE_DEFAULTS: [(&str, &str); 1] = [("Zone Hide", "0")];

const SCAN_NAME: &str = "Scan List Name";
const SCAN_MEMBERS: &str = "Scan Channel Member";
const SCAN_MEMBERS_RX: &str = "Scan Channel Member RX Frequency";
const SCAN_MEMBERS_TX: &str = "Scan Channel Member TX Frequency";

const TG_ID: &str = "Radio ID";
const TG_NAME: &str = "Name";
const TG_CALL_TYPE: &str = "Call Type";
const TG_ALERT: &str = "Call Alert";
const ALERT_NONE: &str = "None";
/// The spelling written for "alert" (what the legacy driver used).
pub(super) const ALERT_ON: &str = "Online Alert";

const RXG_NAME: &str = "Group Name";
const RXG_MEMBERS: &str = "Contact";
const RXG_MEMBER_IDS: &str = "Contact TG/DMR ID";

const RID_NUMBER: &str = "Radio ID";
const RID_NAME: &str = "Name";

// --- detection -----------------------------------------------------------------------------------

/// Every file with the dialect's channel file name (any folder, any capitalization), shortest
/// path first.
fn channel_files<'a>(d: &Dialect, files: &'a FileSet) -> Vec<&'a File> {
    let mut found: Vec<&File> = files
        .iter()
        .filter(|f| f.name().eq_ignore_ascii_case(d.channel_file))
        .collect();
    found.sort_by(|a, b| (a.path.len(), &a.path).cmp(&(b.path.len(), &b.path)));
    found
}

pub(super) fn detect(d: &Dialect, files: &FileSet) -> Detection {
    let candidates = channel_files(d, files);
    let Some(file) = candidates.first() else {
        return Detection::No;
    };
    let mut scratch = Diagnostics::new();
    if let Ok(decoded) = text::decode(&file.path, &file.bytes, ENCODING, None, &mut scratch) {
        let header = decoded.text.lines().next().unwrap_or("").to_lowercase();
        if header.contains("channel type")
            && header.contains("receive frequency")
            && header.contains("contact tg/dmr id")
        {
            // The Alinco CPS has the same columns but says "TX Prohibit".
            return if header.contains("ptt prohibit") {
                Detection::Certain
            } else {
                Detection::Possible
            };
        }
    }
    let dir = directory_of(&file.path);
    let present = [
        d.channel_file,
        d.radio_ids_file,
        d.zone_file,
        d.scan_list_file,
        d.rx_group_file,
        d.talkgroups_files[0],
    ]
    .iter()
    .filter(|name| files.get(&join_path(dir, name)).is_some())
    .count();
    if present >= 3 {
        Detection::Likely
    } else {
        Detection::No
    }
}

// --- loading files -------------------------------------------------------------------------------

/// A table plus the header line exactly as written (to reproduce it when it is unusual).
struct Loaded {
    table: Table,
    raw_header: String,
}

/// The first non-blank line of the file's text.
fn first_line(text: &str) -> String {
    text.lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim_end_matches('\r')
        .to_string()
}

/// The folder the export is read from: the one holding the channel file. If several folders do,
/// the shortest path is used and all are named in a warning, so exports are never mixed.
fn choose_directory(d: &Dialect, files: &FileSet, diags: &mut Diagnostics) -> Option<String> {
    let candidates = channel_files(d, files);
    let chosen = candidates.first()?;
    if candidates.len() > 1 {
        let all: Vec<&str> = candidates.iter().map(|f| f.path.as_str()).collect();
        diags.push(
            Diagnostic::new(
                Code::DuplicateFile,
                format!(
                    "{} was found in several folders ({}); using {}",
                    d.channel_file,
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

fn missing_channel_file(d: &Dialect, files: &FileSet) -> Diagnostic {
    let found: Vec<&str> = files.iter().map(|f| f.path.as_str()).take(8).collect();
    let found = if found.is_empty() {
        "no files".to_string()
    } else {
        found.join(", ")
    };
    Diagnostic::new(
        Code::MissingFile,
        format!(
            "{} was not found in the files you gave plungle (found: {found})",
            d.channel_file
        ),
    )
    .file(d.channel_file)
    .help(
        "In the Anytone CPS choose Tool > Export > Export All and pick an empty folder, then \
         give plungle that whole folder (or zip): Channel.CSV and the other CSV files, plus the \
         .LST file. File names must not be changed.",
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
) -> Result<Option<Loaded>, Fatal> {
    let Some(file) = files.get(&join_path(dir, name)) else {
        return Ok(None);
    };
    let decoded = text::decode(&file.path, &file.bytes, ENCODING, options.encoding, diags)?;
    let raw_header = first_line(&decoded.text);
    Ok(csv_util::read_table(&file.path, &decoded.text, diags)
        .map(|table| Loaded { table, raw_header }))
}

/// Like [`load_table`] for files the conversion can do without: absence is reported at
/// `missing_severity`, and an undecodable file is an error diagnostic instead of a failure.
fn load_optional(
    files: &FileSet,
    dir: &str,
    name: &str,
    consequence: &str,
    missing_severity: Severity,
    options: &ParseOptions,
    diags: &mut Diagnostics,
) -> Option<Loaded> {
    if files.get(&join_path(dir, name)).is_none() {
        diags.push(csv_util::with_severity(
            Diagnostic::new(
                Code::MissingFile,
                format!("{name} was not found; {consequence}"),
            )
            .file(name)
            .help(
                "The Anytone CPS writes many CSV files (Export All); include all of them when \
                 giving plungle the export.",
            ),
            missing_severity,
        ));
        return None;
    }
    match load_table(files, dir, name, options, diags) {
        Ok(loaded) => loaded,
        Err(Fatal(d)) => {
            diags.push(*d);
            None
        }
    }
}

/// Remembers the header line of `loaded` in `kept` if it is not the usual one, so that the same
/// header is written back.
fn note_header(kept: &mut BTreeMap<String, String>, loaded: &Loaded, canonical: &[&str]) {
    let usual: Vec<String> = canonical.iter().map(|c| c.to_string()).collect();
    if loaded.raw_header != quote_all(&usual) {
        kept.insert(
            header_key(file_name(&loaded.table)),
            loaded.raw_header.clone(),
        );
    }
}

/// The file's name without folders (for extras keys).
fn file_name(table: &Table) -> &str {
    table.file.rsplit('/').next().unwrap_or(&table.file)
}

// --- row reading helpers -------------------------------------------------------------------------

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

    fn unresolved(&mut self, column: &str, noun: &str, value: &str, hint: &str) {
        let d = self
            .diag(
                Code::UnresolvedReference,
                column,
                format!(
                    "{column} \"{}\" does not match any {noun}; the reference was dropped",
                    shorten(value)
                ),
            )
            .help(hint.to_string());
        self.diags.push(d);
    }
}

fn provenance(row: &RowReader) -> Option<Provenance> {
    Some(Provenance {
        driver: super::DRIVER_ID.to_string(),
        file: row.file.to_string(),
        line: row.line,
    })
}

fn parse_frequency(text: &str) -> Result<Frequency, String> {
    let f = Frequency::parse_mhz(text).map_err(|e| e.0)?;
    if f.hz() == 0 {
        return Err("frequency must be greater than zero".to_string());
    }
    Ok(f)
}

/// Names of the items of one kind, for references by name alone (first one wins).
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

    /// Registers `name` for `row.id`; a second item with the same name is reported
    /// ([`Code::AmbiguousName`]) and references keep resolving to the first.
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
                .help("Rename one of them in the CPS; the CPS refers to these items by name.");
            row.diags.push(d);
        } else {
            self.first.insert(name.to_string(), (id, row.line));
        }
    }

    fn get(&self, name: &str) -> Option<&Id> {
        self.first.get(name).map(|(id, _)| id)
    }
}

/// Channels by name. Anytone files list a channel's name together with its frequencies (several
/// channels may share a name), so a reference is resolved by all three.
#[derive(Default)]
struct ChannelIndex {
    by_name: HashMap<String, Vec<(Frequency, Frequency, Id, u64)>>,
}

impl ChannelIndex {
    /// Registers a channel; reports one with the same name and frequencies as an earlier one.
    fn add(&mut self, row: &mut RowReader, rx: Frequency, tx: Frequency) {
        let Some(id) = row.id.clone() else { return };
        let list = self.by_name.entry(row.name.clone()).or_default();
        if let Some((_, _, _, first_line)) = list.iter().find(|(r, t, _, _)| *r == rx && *t == tx) {
            let d = row
                .diag(
                    Code::AmbiguousName,
                    "",
                    format!(
                        "another channel has the same name and frequencies (line {first_line}); \
                         references to it use the first one"
                    ),
                )
                .help("Rename one of them in the CPS.");
            row.diags.push(d);
        } else {
            list.push((rx, tx, id, row.line));
        }
    }

    /// The channel called `name` with these frequencies (as written in the file). A name that
    /// matches but not its frequencies still resolves, with a warning; no match is reported.
    fn resolve(
        &self,
        row: &mut RowReader,
        column: &str,
        name: &str,
        rx: &str,
        tx: &str,
    ) -> Option<Id> {
        let Some(candidates) = self.by_name.get(name) else {
            row.unresolved(
                column,
                "channel",
                name,
                "Names must match the channel names in Channel.CSV exactly.",
            );
            return None;
        };
        let wanted = (
            parse_frequency(&row.number_text(rx)).ok(),
            parse_frequency(&row.number_text(tx)).ok(),
        );
        if let (Some(rx), Some(tx)) = wanted
            && let Some((_, _, id, _)) = candidates.iter().find(|(r, t, _, _)| *r == rx && *t == tx)
        {
            return Some(id.clone());
        }
        let (_, _, id, _) = candidates.first()?;
        if wanted.0.is_some() || wanted.1.is_some() {
            let d = row
                .diag(
                    Code::UnresolvedReference,
                    column,
                    format!(
                        "no channel \"{}\" has the frequencies listed here ({rx} / {tx}); the \
                         first channel with that name was used",
                        shorten(name)
                    ),
                )
                .help("The export may have been edited by hand.");
            row.diags.push(d);
        }
        Some(id.clone())
    }
}

/// Talkgroups by name and DMR ID.
#[derive(Default)]
struct TalkgroupIndex {
    by_name: HashMap<String, Vec<(u32, Id, u64)>>,
}

impl TalkgroupIndex {
    fn add(&mut self, row: &mut RowReader, number: DmrNumber) {
        let Some(id) = row.id.clone() else { return };
        let list = self.by_name.entry(row.name.clone()).or_default();
        if let Some((_, _, first_line)) = list.iter().find(|(n, _, _)| *n == number.value()) {
            let d = row
                .diag(
                    Code::AmbiguousName,
                    "",
                    format!(
                        "another talkgroup has the same name and ID (line {first_line}); \
                         references to it use the first one"
                    ),
                )
                .help("Remove the duplicate in the CPS.");
            row.diags.push(d);
        } else {
            list.push((number.value(), id, row.line));
        }
    }

    /// The talkgroup called `name` with DMR ID `number` (text from the file, may be empty).
    fn resolve(&self, row: &mut RowReader, column: &str, name: &str, number: &str) -> Option<Id> {
        let Some(candidates) = self.by_name.get(name) else {
            row.unresolved(
                column,
                "talkgroup",
                name,
                "Add the contact to the talkgroup file, or correct the spelling.",
            );
            return None;
        };
        let wanted = DmrNumber::parse(number).ok().map(DmrNumber::value);
        if let Some(n) = wanted
            && let Some((_, id, _)) = candidates.iter().find(|(c, _, _)| *c == n)
        {
            return Some(id.clone());
        }
        let (_, id, _) = candidates.first()?;
        if wanted.is_some() {
            let d = row
                .diag(
                    Code::UnresolvedReference,
                    column,
                    format!(
                        "no talkgroup \"{}\" has the ID {number}; the first talkgroup with that \
                         name was used",
                        shorten(name)
                    ),
                )
                .help("The export may have been edited by hand.");
            row.diags.push(d);
        }
        Some(id.clone())
    }
}

/// The values of columns plungle does not model, to be kept as extras: columns with a default
/// only when they differ from it, unknown columns when not empty. `modeled` lists the columns the
/// reader handles itself.
fn column_extras(
    table: &Table,
    record: &Record,
    modeled: &[&str],
    defaults: &[(&str, &str)],
    values: &mut BTreeMap<String, String>,
) {
    for (i, header) in table.header().iter().enumerate() {
        let name = header.trim();
        let value = record.field(i);
        if name.is_empty() || super::Dialect::knows_column(modeled, name) {
            continue;
        }
        match defaults.iter().find(|(c, _)| csv_util::same_name(c, name)) {
            Some((_, default)) => {
                if value != *default {
                    values.insert(name.to_string(), value.to_string());
                }
            }
            None if !value.is_empty() => {
                values.insert(name.to_string(), value.to_string());
            }
            None => {}
        }
    }
}

/// The cells of a `|`-separated list column.
fn split_list(text: &str) -> Vec<&str> {
    if text.trim().is_empty() {
        Vec::new()
    } else {
        text.split('|').collect()
    }
}

// --- the whole package ---------------------------------------------------------------------------

pub(super) fn parse_package(
    d: &Dialect,
    files: &FileSet,
    options: &ParseOptions,
    diags: &mut Diagnostics,
) -> Result<Codeplug, Fatal> {
    let Some(dir) = choose_directory(d, files, diags) else {
        return Err(missing_channel_file(d, files).into());
    };
    let dir = dir.as_str();
    let mut codeplug = Codeplug {
        source: Some(d.driver_id.to_string()),
        ..Codeplug::default()
    };
    let mut kept: BTreeMap<String, String> = BTreeMap::new();

    // A channel file that cannot be decoded at all is fatal (garbage given as a channel list).
    let channels = load_table(files, dir, d.channel_file, options, diags)?;
    let radio_ids = load_optional(
        files,
        dir,
        d.radio_ids_file,
        "digital channels cannot name their radio ID",
        Severity::Info,
        options,
        diags,
    );
    // The D578UV CPS calls the talkgroup file ContactTalkGroups.CSV.
    let talkgroup_file_index = d
        .talkgroups_files
        .iter()
        .position(|name| files.get(&join_path(dir, name)).is_some())
        .unwrap_or(0);
    let talkgroup_file = d
        .talkgroups_files
        .get(talkgroup_file_index)
        .copied()
        .unwrap_or(d.talkgroups_files[0]);
    if talkgroup_file_index != 0 {
        kept.insert(TALKGROUPS_FILE_KEY.to_string(), talkgroup_file.to_string());
    }
    let talkgroups = load_optional(
        files,
        dir,
        talkgroup_file,
        "DMR channels cannot refer to contacts",
        Severity::Warning,
        options,
        diags,
    );
    let rx_groups = load_optional(
        files,
        dir,
        d.rx_group_file,
        "there are no receive group lists",
        Severity::Info,
        options,
        diags,
    );
    let scan_lists = load_optional(
        files,
        dir,
        d.scan_list_file,
        "there are no scan lists",
        Severity::Info,
        options,
        diags,
    );
    let zones = load_optional(
        files,
        dir,
        d.zone_file,
        "there are no zones",
        Severity::Warning,
        options,
        diags,
    );

    // Files refer to each other by name, so read them in dependency order.
    let mut radio_id_names = NameTable::new(ItemKind::RadioId);
    if let Some(loaded) = &radio_ids {
        note_header(&mut kept, loaded, d.radio_id_columns);
        codeplug.radio_ids = parse_radio_ids(&loaded.table, &mut radio_id_names, diags);
    }
    let mut talkgroup_index = TalkgroupIndex::default();
    if let Some(loaded) = &talkgroups {
        note_header(&mut kept, loaded, d.talkgroup_columns);
        codeplug.talkgroups = parse_talkgroups(&loaded.table, &mut talkgroup_index, diags);
    }
    let mut rx_group_names = NameTable::new(ItemKind::TalkgroupList);
    if let Some(loaded) = &rx_groups {
        note_header(&mut kept, loaded, d.rx_group_columns);
        codeplug.talkgroup_lists =
            parse_rx_groups(&loaded.table, &talkgroup_index, &mut rx_group_names, diags);
    }
    // Scan lists and channels refer to each other: read the scan lists' names first.
    let mut scan_list_names = NameTable::new(ItemKind::ScanList);
    let mut scan_rows = Vec::new();
    if let Some(loaded) = &scan_lists {
        note_header(&mut kept, loaded, d.scan_list_columns);
        scan_rows = read_scan_list_rows(d, &loaded.table, &mut scan_list_names, diags);
    }
    let mut channel_index = ChannelIndex::default();
    if let Some(loaded) = &channels {
        note_header(&mut kept, loaded, d.channel_columns);
        let references = References {
            talkgroups: &talkgroup_index,
            rx_groups: &rx_group_names,
            scan_lists: &scan_list_names,
            radio_ids: &radio_id_names,
        };
        let parsed = parse_channels(
            d,
            &loaded.table,
            &references,
            &codeplug,
            &mut channel_index,
            diags,
        );
        codeplug.channels = parsed.channels;
        if !parsed.vfo_rows.is_empty() {
            kept.insert(VFO_ROWS_KEY.to_string(), parsed.vfo_rows.join("\n"));
        }
    }
    if let Some(loaded) = &zones {
        note_header(&mut kept, loaded, d.zone_columns);
        codeplug.zones = parse_zones(&loaded.table, &channel_index, diags);
    }
    codeplug.scan_lists = finish_scan_lists(scan_rows, &channel_index, diags);

    keep_other_files(d, files, dir, options, &mut kept);
    report_unused_files(d, files, dir, talkgroup_file, diags);
    codeplug.extras = own_extras(kept);
    Ok(codeplug)
}

/// Keeps every other file of the export (APRS, HotKey, OptionalSetting, ...) verbatim, so that
/// writing the codeplug back gives the CPS everything it exported; the `.LST` file's name is kept
/// too. Other radios ignore all of it.
fn keep_other_files(
    d: &Dialect,
    files: &FileSet,
    dir: &str,
    options: &ParseOptions,
    kept: &mut BTreeMap<String, String>,
) {
    let modeled = [
        d.channel_file,
        d.radio_ids_file,
        d.zone_file,
        d.scan_list_file,
        d.rx_group_file,
        d.talkgroups_files[0],
        d.talkgroups_files[1],
    ];
    for file in files.iter() {
        if directory_of(&file.path) != dir {
            continue;
        }
        let name = file.name();
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(&d.list_extension.to_ascii_lowercase()) {
            kept.entry(LIST_FILE_KEY.to_string())
                .or_insert_with(|| name.to_string());
        } else if lower.ends_with(".csv") && !modeled.iter().any(|m| m.eq_ignore_ascii_case(name)) {
            // Not `text::decode`: it refuses NUL characters, and the CPS writes some into
            // AMAir.CSV. These files are only passed through, so no binary check is needed.
            let (encoding, _, bom_len) = text::detect(&file.bytes, ENCODING, options.encoding);
            let body = file.bytes.get(bom_len..).unwrap_or_default();
            let (decoded, _) = encoding.inner().decode_without_bom_handling(body);
            kept.insert(name.to_string(), normalize_newlines(&decoded));
        }
    }
}

/// Tells the user about files in the package that were not read.
fn report_unused_files(
    d: &Dialect,
    files: &FileSet,
    dir: &str,
    talkgroup_file: &str,
    diags: &mut Diagnostics,
) {
    for file in files.iter() {
        let lower = file.path.to_ascii_lowercase();
        let same_dir = directory_of(&file.path) == dir;
        let message = if lower.ends_with(".rdt") || lower.ends_with(".dcf") {
            Some(format!(
                "{} is an Anytone CPS codeplug file, which this driver does not read; only the CSV export is used (the anytone_*_rdt formats read .rdt files)",
                file.path
            ))
        } else if lower.ends_with(".csv") && !same_dir {
            Some(format!(
                "{} was not used; the Anytone files are read from {}",
                file.path,
                if dir.is_empty() {
                    "the top folder"
                } else {
                    dir
                }
            ))
        } else if same_dir
            && d.talkgroups_files
                .iter()
                .any(|n| n.eq_ignore_ascii_case(file.name()))
            && !file.name().eq_ignore_ascii_case(talkgroup_file)
        {
            Some(format!(
                "{} was not used; the talkgroups were read from {talkgroup_file}",
                file.path
            ))
        } else {
            None
        };
        if let Some(message) = message {
            diags.push(Diagnostic::new(Code::UnusedFile, message).file(&file.path));
        }
    }
}

// --- RadioIDList.CSV, TalkGroups.CSV, ReceiveGroupCallList.CSV ------------------------------------

fn parse_radio_ids(table: &Table, names: &mut NameTable, diags: &mut Diagnostics) -> Vec<RadioId> {
    if !csv_util::require_columns(table, &[RID_NUMBER, RID_NAME], diags) {
        return Vec::new();
    }
    let modeled = ["No.", RID_NUMBER, RID_NAME];
    csv_util::report_unknown_columns(
        table,
        |c| super::Dialect::knows_column(&modeled, c),
        "Anytone",
        diags,
    );
    let (Some(number_col), Some(name_col)) = (table.find(RID_NUMBER), table.find(RID_NAME)) else {
        return Vec::new();
    };
    let mut ids = IdAllocator::new();
    let mut radio_ids = Vec::new();
    for record in &table.records {
        let mut row = RowReader::new(table, record.line, ItemKind::RadioId, diags);
        let name = record.field(name_col).to_string();
        row.name = name.clone();
        let number = match DmrNumber::parse(record.field(number_col)) {
            Ok(n) => n,
            Err(e) => {
                row.skip(
                    RID_NUMBER,
                    &format!("{} (a DMR ID is a number from 1 to 16777215)", e.0),
                    "Correct the radio ID in the CPS and export again.",
                );
                continue;
            }
        };
        row.id = Some(ids.allocate(&name, "id"));
        let mut values = BTreeMap::new();
        column_extras(table, record, &modeled, &[], &mut values);
        names.add(&name, &mut row);
        let Some(id) = row.id.clone() else { continue };
        radio_ids.push(RadioId {
            id,
            name,
            number,
            provenance: provenance(&row),
            extras: own_extras(values),
        });
    }
    radio_ids
}

fn parse_talkgroups(
    table: &Table,
    index: &mut TalkgroupIndex,
    diags: &mut Diagnostics,
) -> Vec<Talkgroup> {
    if !csv_util::require_columns(table, &[TG_ID, TG_NAME], diags) {
        return Vec::new();
    }
    csv_util::report_missing_optional(
        table,
        &[TG_CALL_TYPE, TG_ALERT],
        "Group calls without alert are assumed",
        diags,
    );
    let modeled = ["No.", TG_ID, TG_NAME, TG_CALL_TYPE, TG_ALERT];
    csv_util::report_unknown_columns(
        table,
        |c| super::Dialect::knows_column(&modeled, c),
        "Anytone",
        diags,
    );
    let (Some(id_col), Some(name_col)) = (table.find(TG_ID), table.find(TG_NAME)) else {
        return Vec::new();
    };
    let type_col = table.find(TG_CALL_TYPE);
    let alert_col = table.find(TG_ALERT);

    let mut ids = IdAllocator::new();
    let mut talkgroups = Vec::new();
    for record in &table.records {
        let mut row = RowReader::new(table, record.line, ItemKind::Talkgroup, diags);
        let name = record.field(name_col).to_string();
        row.name = name.clone();
        if name.trim().is_empty() {
            row.skip(
                TG_NAME,
                "the contact has no name",
                "Give the contact a name in the CPS.",
            );
            continue;
        }
        let number = match DmrNumber::parse(record.field(id_col)) {
            Ok(n) => n,
            Err(e) => {
                row.skip(
                    TG_ID,
                    &format!("{} (a DMR ID is a number from 1 to 16777215)", e.0),
                    "Correct the ID in the CPS and export again.",
                );
                continue;
            }
        };
        row.id = Some(ids.allocate(&name, "tg"));
        let call_type = match type_col {
            None => CallType::Group,
            Some(i) => {
                let raw = record.field(i);
                row.soft(
                    TG_CALL_TYPE,
                    raw,
                    vocab::parse_call_type(raw),
                    CallType::Group,
                    "Group Call",
                    "Call Type is Group Call, Private Call or All Call.",
                )
            }
        };
        let mut values = BTreeMap::new();
        let mut alert = false;
        if let Some(i) = alert_col {
            let raw = record.field(i).trim();
            if !raw.eq_ignore_ascii_case(ALERT_NONE) && !raw.is_empty() {
                alert = true;
                if raw != ALERT_ON {
                    values.insert(TG_ALERT.to_string(), raw.to_string());
                }
            }
        }
        column_extras(table, record, &modeled, &[], &mut values);
        index.add(&mut row, number);
        let Some(id) = row.id.clone() else { continue };
        talkgroups.push(Talkgroup {
            id,
            name,
            number,
            call_type,
            alert,
            provenance: provenance(&row),
            extras: own_extras(values),
        });
    }
    talkgroups
}

fn parse_rx_groups(
    table: &Table,
    talkgroups: &TalkgroupIndex,
    names: &mut NameTable,
    diags: &mut Diagnostics,
) -> Vec<TalkgroupList> {
    if !csv_util::require_columns(table, &[RXG_NAME], diags) {
        return Vec::new();
    }
    let modeled = ["No.", RXG_NAME, RXG_MEMBERS, RXG_MEMBER_IDS];
    csv_util::report_unknown_columns(
        table,
        |c| super::Dialect::knows_column(&modeled, c),
        "Anytone",
        diags,
    );
    let Some(name_col) = table.find(RXG_NAME) else {
        return Vec::new();
    };
    let members_col = table.find(RXG_MEMBERS);
    let member_ids_col = table.find(RXG_MEMBER_IDS);

    let mut ids = IdAllocator::new();
    let mut lists = Vec::new();
    for record in &table.records {
        let mut row = RowReader::new(table, record.line, ItemKind::TalkgroupList, diags);
        let name = record.field(name_col).to_string();
        row.name = name.clone();
        if name.trim().is_empty() {
            row.skip(
                RXG_NAME,
                "the list has no name",
                "Give the receive group list a name in the CPS.",
            );
            continue;
        }
        row.id = Some(ids.allocate(&name, "rxg"));
        let member_names = split_list(members_col.map_or("", |i| record.field(i)));
        let member_numbers = split_list(member_ids_col.map_or("", |i| record.field(i)));
        let mut members = Vec::new();
        for (position, member) in member_names.iter().enumerate() {
            let number = member_numbers.get(position).copied().unwrap_or("");
            if let Some(id) = talkgroups.resolve(&mut row, RXG_MEMBERS, member, number) {
                members.push(id);
            }
        }
        let mut values = BTreeMap::new();
        column_extras(table, record, &modeled, &[], &mut values);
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

// --- Channel.CSV ---------------------------------------------------------------------------------

/// What a channel's cells can refer to.
struct References<'a> {
    talkgroups: &'a TalkgroupIndex,
    rx_groups: &'a NameTable,
    scan_lists: &'a NameTable,
    radio_ids: &'a NameTable,
}

/// Where the columns of Channel.CSV are, found by name. Only the first four are required.
struct ChannelColumns {
    name: usize,
    kind: usize,
    rx: usize,
    tx: usize,
    number: Option<usize>,
    power: Option<usize>,
    bandwidth: Option<usize>,
    decode: Option<usize>,
    encode: Option<usize>,
    contact: Option<usize>,
    call_type: Option<usize>,
    contact_id: Option<usize>,
    radio_id: Option<usize>,
    permit: Option<usize>,
    squelch_mode: Option<usize>,
    color: Option<usize>,
    slot: Option<usize>,
    scan_list: Option<usize>,
    rx_group: Option<usize>,
    ptt_prohibit: Option<usize>,
}

impl ChannelColumns {
    fn locate(d: &Dialect, table: &Table, diags: &mut Diagnostics) -> Option<ChannelColumns> {
        let required = [CH_NAME, CH_TYPE, CH_RX, CH_TX];
        if !csv_util::require_columns(table, &required, diags) {
            return None;
        }
        let optional: Vec<&str> = d
            .channel_columns
            .iter()
            .copied()
            .filter(|c| !required.contains(c))
            .filter(|c| {
                [
                    CH_POWER,
                    CH_BANDWIDTH,
                    CH_DECODE,
                    CH_ENCODE,
                    CH_CONTACT,
                    CH_RADIO_ID,
                    CH_PERMIT,
                    CH_SQUELCH_MODE,
                    CH_COLOR,
                    CH_SLOT,
                    CH_SCAN_LIST,
                    CH_RX_GROUP,
                ]
                .contains(c)
            })
            .collect();
        if table.find(CH_PTT_PROHIBIT).is_none() && table.find(CH_TX_PROHIBIT).is_none() {
            // Without it receive-only channels would read as transmitting channels.
            diags.push(csv_util::with_severity(
                Diagnostic::new(
                    Code::MissingColumn,
                    format!(
                        "{} has no \"{CH_PTT_PROHIBIT}\" column, so plungle cannot tell which channels are receive only; every channel is read as able to transmit",
                        table.file
                    ),
                )
                .file(&table.file)
                .line(1)
                .column(CH_PTT_PROHIBIT)
                .help("Check receive-only channels before transmitting. Export again from the CPS, or add the column."),
                Severity::Warning,
            ));
        }
        csv_util::report_missing_optional(
            table,
            &optional,
            "Anytone defaults are used for them",
            diags,
        );
        csv_util::report_unknown_columns(table, |c| d.knows_channel_column(c), "Anytone", diags);
        let find = |name: &str| table.find(name);
        Some(ChannelColumns {
            name: find(CH_NAME)?,
            kind: find(CH_TYPE)?,
            rx: find(CH_RX)?,
            tx: find(CH_TX)?,
            number: find(CH_NUMBER),
            power: find(CH_POWER),
            bandwidth: find(CH_BANDWIDTH),
            decode: find(CH_DECODE),
            encode: find(CH_ENCODE),
            contact: find(CH_CONTACT),
            call_type: find(CH_CALL_TYPE),
            contact_id: find(CH_CONTACT_ID),
            radio_id: find(CH_RADIO_ID),
            permit: find(CH_PERMIT),
            squelch_mode: find(CH_SQUELCH_MODE),
            color: find(CH_COLOR),
            slot: find(CH_SLOT),
            scan_list: find(CH_SCAN_LIST),
            rx_group: find(CH_RX_GROUP),
            ptt_prohibit: find(CH_PTT_PROHIBIT).or_else(|| find(CH_TX_PROHIBIT)),
        })
    }
}

struct ParsedChannels {
    channels: Vec<Channel>,
    /// The VFO A/B rows (channel numbers above 4000), as CSV lines, kept for same-driver output.
    vfo_rows: Vec<String>,
}

/// What an analog channel's contact and radio ID cells hold when the user never touched them:
/// the CPS fills in the first contact and the first radio ID.
struct Defaults {
    contact: Option<(String, String, String)>,
    radio_id: Option<String>,
}

fn parse_channels(
    d: &Dialect,
    table: &Table,
    references: &References,
    codeplug: &Codeplug,
    index: &mut ChannelIndex,
    diags: &mut Diagnostics,
) -> ParsedChannels {
    let mut result = ParsedChannels {
        channels: Vec::new(),
        vfo_rows: Vec::new(),
    };
    let Some(cols) = ChannelColumns::locate(d, table, diags) else {
        return result;
    };
    let defaults = Defaults {
        contact: codeplug.talkgroups.first().map(|t| {
            (
                t.name.clone(),
                vocab::call_type_text(t.call_type).to_string(),
                t.number.value().to_string(),
            )
        }),
        radio_id: codeplug.radio_ids.first().map(|r| r.name.clone()),
    };
    let newer = d.is_newer_layout(table.header());
    let mut ids = IdAllocator::new();
    let mut previous_number = 0u64;
    for record in &table.records {
        let number = cols
            .number
            .and_then(|i| record.field(i).trim().parse::<u64>().ok());
        if number.is_some_and(|n| n > MAX_CHANNEL_NUMBER) {
            result.vfo_rows.push(quote_all(record.fields()));
            continue;
        }
        // Channel numbers are slots; gaps are kept as an extra on the channel after the gap.
        let number_extra = match number {
            Some(n) if n != previous_number + 1 => Some(n.to_string()),
            _ => None,
        };
        previous_number = number.unwrap_or(previous_number + 1);
        let reader = ChannelReader {
            d,
            table,
            cols: &cols,
            references,
            defaults: &defaults,
            newer,
        };
        if let Some(mut channel) = reader.parse_row(record, &mut ids, index, diags) {
            if let Some(n) = number_extra {
                channel
                    .extras
                    .entry(d.driver_id.to_string())
                    .or_default()
                    .insert(CH_NUMBER.to_string(), n);
            }
            result.channels.push(channel);
        }
    }
    result
}

struct ChannelReader<'a> {
    d: &'a Dialect,
    table: &'a Table,
    cols: &'a ChannelColumns,
    references: &'a References<'a>,
    defaults: &'a Defaults,
    newer: bool,
}

impl ChannelReader<'_> {
    /// Reads one row. A row without a usable name, type, or frequency is skipped (never guess a
    /// frequency); any other bad value is replaced by a default and reported.
    fn parse_row(
        &self,
        record: &Record,
        ids: &mut IdAllocator,
        index: &mut ChannelIndex,
        diags: &mut Diagnostics,
    ) -> Option<Channel> {
        let cols = self.cols;
        let mut row = RowReader::new(self.table, record.line, ItemKind::Channel, diags);
        let cell = |i: Option<usize>| i.map(|i| record.field(i));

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
        let channel_type = match vocab::parse_channel_type(record.field(cols.kind)) {
            Ok(t) => t,
            Err(problem) => {
                row.skip(
                    CH_TYPE,
                    &problem,
                    "Channel Type must be A-Analog or D-Digital (plungle has no other modes).",
                );
                return None;
            }
        };
        let digital = channel_type.tx_digital();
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

        let mut values = BTreeMap::new();
        if channel_type.is_mixed() {
            let d = row
                .diag(
                    Code::UnsupportedFeature,
                    CH_TYPE,
                    format!(
                        "Channel Type \"{}\" receives both analog and digital; plungle keeps only the transmit mode ({})",
                        channel_type.text(),
                        if digital { "DMR" } else { "analog FM" }
                    ),
                )
                .help("Other radios get a plain analog or digital channel; the mixed mode is kept when converting Anytone to Anytone.");
            row.diags.push(d);
            values.insert(CH_TYPE.to_string(), channel_type.text().to_string());
        }

        let power = match cell(cols.power) {
            None => Power::Default,
            Some(raw) => match vocab::parse_power(self.d, raw) {
                Ok(mw) => Power::Milliwatts(mw),
                Err(problem) => row.soft(
                    CH_POWER,
                    raw,
                    Err(problem),
                    Power::Default,
                    "the default power",
                    "Transmit Power is Low, Mid, High or Turbo.",
                ),
            },
        };
        // Safe reading of a value that cannot be understood: transmit never.
        let rx_only = match cell(cols.ptt_prohibit) {
            None => false,
            Some(raw) => row.soft(
                CH_PTT_PROHIBIT,
                raw,
                vocab::parse_on_off(raw),
                true,
                "On (receive only, to be safe)",
                "PTT Prohibit is On or Off.",
            ),
        };
        let tx_permit = match cell(cols.permit) {
            None => Default::default(),
            Some(raw) => row.soft(
                CH_PERMIT,
                raw,
                vocab::parse_permit(raw),
                crate::model::TxPermit::ChannelFree,
                "Channel Free (transmit only when the channel is clear, to be safe)",
                "Busy Lock/TX Permit is Off, Always, Channel Free, Different CDT, Same Color Code or Different Color Code.",
            ),
        };
        let scan_list = self.reference(
            &mut row,
            self.references.scan_lists,
            CH_SCAN_LIST,
            "scan list",
            cell(cols.scan_list),
        );

        let mode = if digital {
            self.digital_settings(&mut row, record, &mut values)
        } else {
            self.analog_settings(&mut row, record, &mut values)
        };
        self.radio_id_and_contact(&mut row, record, digital, &mode, &mut values);
        self.other_columns(record, digital, &mut values);

        index.add(&mut row, rx_frequency, tx_frequency);
        let id = row.id.clone()?;
        Some(Channel {
            id,
            name,
            rx_frequency,
            tx_frequency,
            rx_only,
            power,
            tx_timeout: Timeout::Default,
            tx_permit,
            scan: ChannelScan {
                skip_zone: false,
                skip_all: false,
                scan_list,
            },
            mode,
            provenance: provenance(&row),
            extras: own_extras(values),
        })
    }

    /// A reference by name alone: `None`/empty means no reference.
    fn reference(
        &self,
        row: &mut RowReader,
        names: &NameTable,
        column: &str,
        noun: &str,
        raw: Option<&str>,
    ) -> Option<Id> {
        let value = raw?;
        if value.trim().is_empty() || value.trim().eq_ignore_ascii_case("None") {
            return None;
        }
        if let Some(id) = names.get(value) {
            return Some(id.clone());
        }
        row.unresolved(
            column,
            noun,
            value,
            "Names must match exactly between files. Add the item to its file, or correct the spelling.",
        );
        None
    }

    fn analog_settings(
        &self,
        row: &mut RowReader,
        record: &Record,
        values: &mut BTreeMap<String, String>,
    ) -> Mode {
        let cols = self.cols;
        let cell = |i: Option<usize>| i.map(|i| record.field(i));
        let bandwidth = match cell(cols.bandwidth) {
            None => FmSettings::WIDE,
            Some(raw) => {
                let text = row.number_text(raw);
                row.soft(
                    CH_BANDWIDTH,
                    raw,
                    vocab::parse_bandwidth(&text),
                    FmSettings::WIDE,
                    "25K (wide)",
                    "Band Width is 12.5K or 25K.",
                )
            }
        };
        let decode_raw = cell(cols.decode).unwrap_or("Off");
        let mut rx_tone = self.tone(row, CH_DECODE, cell(cols.decode));
        let tx_tone = self.tone(row, CH_ENCODE, cell(cols.encode));
        let squelch_mode = cell(cols.squelch_mode).map(str::trim);
        if squelch_mode.is_some_and(|m| m.eq_ignore_ascii_case("Carrier")) && rx_tone.is_some() {
            // The radio ignores the decode tone while squelch is carrier-only, so using it would
            // change how the channel receives.
            let d = row
                .diag(
                    Code::InvalidValue,
                    CH_DECODE,
                    format!(
                        "{CH_DECODE} is {decode_raw}, but {CH_SQUELCH_MODE} is Carrier, so the radio does not use that tone; no receive tone is used"
                    ),
                )
                .help("Set Squelch Mode to CTCSS/DCS in the CPS if the tone is wanted.")
                .change(decode_raw, "Off");
            row.diags.push(d);
            values.insert(CH_DECODE.to_string(), decode_raw.trim().to_string());
            rx_tone = None;
        }
        let derived = if rx_tone.is_some() {
            "CTCSS/DCS"
        } else {
            "Carrier"
        };
        if let Some(actual) = squelch_mode
            && actual != derived
        {
            values.insert(CH_SQUELCH_MODE.to_string(), actual.to_string());
        }
        Mode::Fm(FmSettings {
            bandwidth,
            squelch: Squelch::Default,
            rx_tone,
            tx_tone,
        })
    }

    fn tone(&self, row: &mut RowReader, column: &str, raw: Option<&str>) -> Option<Tone> {
        let raw = raw?;
        let text = row.number_text(raw);
        row.soft(
            column,
            raw,
            vocab::parse_tone(&text),
            None,
            "no tone",
            "Tones are Off, a CTCSS frequency such as 100.0, or a DCS code such as D023N.",
        )
    }

    fn digital_settings(
        &self,
        row: &mut RowReader,
        record: &Record,
        _values: &mut BTreeMap<String, String>,
    ) -> Mode {
        let cols = self.cols;
        let cell = |i: Option<usize>| i.map(|i| record.field(i));
        let color_code = match cell(cols.color) {
            None => default_color_code(),
            Some(raw) => row.soft(
                CH_COLOR,
                raw,
                parse_color_code(raw),
                default_color_code(),
                "color code 1",
                "Color Code is a number from 0 to 15.",
            ),
        };
        let timeslot = match cell(cols.slot) {
            None => Timeslot::One,
            Some(raw) => row.soft(
                CH_SLOT,
                raw,
                parse_timeslot(raw),
                Timeslot::One,
                "timeslot 1",
                "Slot is 1 or 2.",
            ),
        };
        let talkgroup = cell(cols.contact).and_then(|name| {
            let name = name.trim();
            if name.is_empty() || name.eq_ignore_ascii_case("None") {
                return None;
            }
            let number = cell(cols.contact_id).unwrap_or("");
            self.references
                .talkgroups
                .resolve(row, CH_CONTACT, name, number)
        });
        let talkgroup_list = self.reference(
            row,
            self.references.rx_groups,
            CH_RX_GROUP,
            "receive group list",
            cell(cols.rx_group),
        );
        // The radio ID cell names an entry of RadioIDList.CSV. If it names none, the text is kept
        // as an extra (see `radio_id_and_contact`).
        let radio_id = cell(cols.radio_id)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .and_then(|name| self.references.radio_ids.get(name).cloned());
        Mode::Dmr(DmrSettings {
            timeslot,
            color_code,
            talkgroup,
            talkgroup_list,
            radio_id,
        })
    }

    /// The radio ID (digital: a reference; analog: kept only when it is not the first ID) and the
    /// contact cells of analog channels (kept only when they are not the first contact).
    fn radio_id_and_contact(
        &self,
        row: &mut RowReader,
        record: &Record,
        digital: bool,
        mode: &Mode,
        values: &mut BTreeMap<String, String>,
    ) {
        let cols = self.cols;
        let cell = |i: Option<usize>| i.map(|i| record.field(i));
        if let Some(raw) = cell(cols.radio_id) {
            let first = self.defaults.radio_id.as_deref();
            let resolved = matches!(
                mode,
                Mode::Dmr(DmrSettings {
                    radio_id: Some(_),
                    ..
                })
            );
            if digital && !raw.trim().is_empty() && !resolved {
                row.unresolved(
                    CH_RADIO_ID,
                    "radio ID",
                    raw,
                    "Add the radio ID to RadioIDList.CSV, or correct the spelling.",
                );
            }
            if !resolved && Some(raw) != first {
                values.insert(CH_RADIO_ID.to_string(), raw.to_string());
            }
        }
        if !digital {
            let triple = (
                cell(cols.contact).unwrap_or(""),
                cell(cols.call_type).unwrap_or(""),
                cell(cols.contact_id).unwrap_or(""),
            );
            let default = self.defaults.contact.as_ref();
            let is_default = match default {
                Some((n, t, i)) => triple == (n.as_str(), t.as_str(), i.as_str()),
                None => triple == ("", "", ""),
            };
            if !is_default {
                values.insert(CH_CONTACT.to_string(), triple.0.to_string());
                values.insert(CH_CALL_TYPE.to_string(), triple.1.to_string());
                values.insert(CH_CONTACT_ID.to_string(), triple.2.to_string());
            }
        }
    }

    /// The remaining columns: kept as extras when they differ from the CPS default.
    fn other_columns(&self, record: &Record, digital: bool, values: &mut BTreeMap<String, String>) {
        for (i, header) in self.table.header().iter().enumerate() {
            let name = header.trim();
            if name.is_empty() {
                continue;
            }
            let value = record.field(i);
            match self.d.channel_column(self.newer, name, digital) {
                ColumnKind::Default(default) => {
                    if value != default {
                        values.insert(name.to_string(), value.to_string());
                    }
                }
                ColumnKind::Modeled => {}
                ColumnKind::Unknown => {
                    if !self.d.knows_channel_column(name) && !value.is_empty() {
                        values.insert(name.to_string(), value.to_string());
                    }
                }
            }
        }
    }
}

fn default_color_code() -> ColorCode {
    // 1 is the CPS default for a new digital channel (docs/radios/anytone_x78.md).
    ColorCode::new(1).unwrap_or_default()
}

fn parse_color_code(text: &str) -> Result<ColorCode, String> {
    let t = text.trim();
    let value: u8 = t
        .parse()
        .map_err(|_| format!("\"{t}\" is not a color code (0-15)"))?;
    ColorCode::new(value).map_err(|e| e.0)
}

fn parse_timeslot(text: &str) -> Result<Timeslot, String> {
    match text.trim() {
        "1" => Ok(Timeslot::One),
        "2" => Ok(Timeslot::Two),
        t => Err(format!("\"{t}\" is not timeslot 1 or 2")),
    }
}

// --- Zone.CSV and ScanList.CSV -------------------------------------------------------------------

/// The column called `name`, or (the D578UV CPS leaves the "B Channel" header blank) a column with
/// a blank header at `position`.
fn find_or_blank(table: &Table, name: &str, position: usize) -> Option<usize> {
    table.find(name).or_else(|| {
        table
            .header()
            .get(position)
            .filter(|h| h.trim().is_empty())
            .map(|_| position)
    })
}

fn parse_zones(table: &Table, channels: &ChannelIndex, diags: &mut Diagnostics) -> Vec<Zone> {
    if !csv_util::require_columns(table, &[ZONE_NAME], diags) {
        return Vec::new();
    }
    let modeled = [
        "No.",
        ZONE_NAME,
        ZONE_MEMBERS,
        ZONE_MEMBERS_RX,
        ZONE_MEMBERS_TX,
        ZONE_A,
        ZONE_A_RX,
        ZONE_A_TX,
        ZONE_B,
        ZONE_B_RX,
        ZONE_B_TX,
    ];
    csv_util::report_unknown_columns(
        table,
        |c| {
            super::Dialect::knows_column(&modeled, c)
                || ZONE_DEFAULTS.iter().any(|(z, _)| csv_util::same_name(z, c))
        },
        "Anytone",
        diags,
    );
    let Some(name_col) = table.find(ZONE_NAME) else {
        return Vec::new();
    };
    let members_col = table.find(ZONE_MEMBERS);
    let rx_col = table.find(ZONE_MEMBERS_RX);
    let tx_col = table.find(ZONE_MEMBERS_TX);
    let a_cols = (
        table.find(ZONE_A),
        table.find(ZONE_A_RX),
        table.find(ZONE_A_TX),
    );
    let b_cols = (
        find_or_blank(table, ZONE_B, ZONE_B_POSITION),
        table.find(ZONE_B_RX),
        table.find(ZONE_B_TX),
    );
    // The blank "B Channel" header is a known quirk, not an unknown column.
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
        let members = resolve_members(
            &mut row,
            channels,
            ZONE_MEMBERS,
            members_col.map_or("", |i| record.field(i)),
            rx_col.map_or("", |i| record.field(i)),
            tx_col.map_or("", |i| record.field(i)),
        );
        let mut values = BTreeMap::new();
        // The A and B channels (the zone's two selected channels) are kept when they are not
        // the first two members. They may be any channel, so they are stored by id.
        let a = resolve_selected(&mut row, channels, ZONE_A, a_cols, record);
        let b = resolve_selected(&mut row, channels, ZONE_B, b_cols, record);
        let default_a = members.first();
        let default_b = members.get(1).or(default_a);
        if let Some(a) = a
            && Some(&a) != default_a
        {
            values.insert(ZONE_A_KEY.to_string(), a.as_str().to_string());
        }
        if let Some(b) = b
            && Some(&b) != default_b
        {
            values.insert(ZONE_B_KEY.to_string(), b.as_str().to_string());
        }
        column_extras(table, record, &modeled, &ZONE_DEFAULTS, &mut values);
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

/// A zone's A or B channel: its name and frequency columns, if filled in.
fn resolve_selected(
    row: &mut RowReader,
    channels: &ChannelIndex,
    column: &str,
    cols: (Option<usize>, Option<usize>, Option<usize>),
    record: &Record,
) -> Option<Id> {
    let (name, rx, tx) = cols;
    let name = record.field(name?);
    if name.trim().is_empty() {
        return None;
    }
    channels.resolve(
        row,
        column,
        name,
        rx.map_or("", |i| record.field(i)),
        tx.map_or("", |i| record.field(i)),
    )
}

/// Resolves the `|`-separated members of a zone or scan list with their frequencies.
fn resolve_members(
    row: &mut RowReader,
    channels: &ChannelIndex,
    column: &str,
    names: &str,
    rx: &str,
    tx: &str,
) -> Vec<Id> {
    let names = split_list(names);
    let rx = split_list(rx);
    let tx = split_list(tx);
    let mut members = Vec::new();
    for (position, name) in names.iter().enumerate() {
        let rx = rx.get(position).copied().unwrap_or("");
        let tx = tx.get(position).copied().unwrap_or("");
        if let Some(id) = channels.resolve(row, column, name, rx, tx) {
            members.push(id);
        }
    }
    members
}

/// A scan list row read before the channels are known.
struct ScanListRow {
    id: Id,
    name: String,
    line: u64,
    file: String,
    members: Vec<(String, String, String)>,
    extras: BTreeMap<String, String>,
    column: &'static str,
    decimal_comma: bool,
}

fn read_scan_list_rows(
    d: &Dialect,
    table: &Table,
    names: &mut NameTable,
    diags: &mut Diagnostics,
) -> Vec<ScanListRow> {
    if !csv_util::require_columns(table, &[SCAN_NAME], diags) {
        return Vec::new();
    }
    let modeled = [
        "No.",
        SCAN_NAME,
        SCAN_MEMBERS,
        SCAN_MEMBERS_RX,
        SCAN_MEMBERS_TX,
    ];
    let defaults = d.scan_list_defaults;
    csv_util::report_unknown_columns(
        table,
        |c| {
            super::Dialect::knows_column(&modeled, c)
                || defaults.iter().any(|(s, _)| csv_util::same_name(s, c))
        },
        "Anytone",
        diags,
    );
    let Some(name_col) = table.find(SCAN_NAME) else {
        return Vec::new();
    };
    let members_col = table.find(SCAN_MEMBERS);
    let rx_col = table.find(SCAN_MEMBERS_RX);
    let tx_col = table.find(SCAN_MEMBERS_TX);
    let mut ids = IdAllocator::new();
    let mut rows = Vec::new();
    for record in &table.records {
        let mut row = RowReader::new(table, record.line, ItemKind::ScanList, diags);
        let name = record.field(name_col).to_string();
        row.name = name.clone();
        if name.trim().is_empty() {
            row.skip(
                SCAN_NAME,
                "the scan list has no name",
                "Give the scan list a name in the CPS.",
            );
            continue;
        }
        row.id = Some(ids.allocate(&name, "scan"));
        names.add(&name, &mut row);
        let Some(id) = row.id.clone() else { continue };
        let member_names = split_list(members_col.map_or("", |i| record.field(i)));
        let rx = split_list(rx_col.map_or("", |i| record.field(i)));
        let tx = split_list(tx_col.map_or("", |i| record.field(i)));
        let members = member_names
            .iter()
            .enumerate()
            .map(|(p, n)| {
                (
                    n.to_string(),
                    rx.get(p).copied().unwrap_or("").to_string(),
                    tx.get(p).copied().unwrap_or("").to_string(),
                )
            })
            .collect();
        let mut extras = BTreeMap::new();
        column_extras(table, record, &modeled, defaults, &mut extras);
        rows.push(ScanListRow {
            id,
            name,
            line: record.line,
            file: table.file.clone(),
            members,
            extras,
            column: SCAN_MEMBERS,
            decimal_comma: table.decimal_comma(),
        });
    }
    rows
}

/// Resolves the members of the scan lists, now that the channels are known.
fn finish_scan_lists(
    rows: Vec<ScanListRow>,
    channels: &ChannelIndex,
    diags: &mut Diagnostics,
) -> Vec<ScanList> {
    let mut lists = Vec::new();
    for scan in rows {
        let mut row = RowReader {
            file: &scan.file,
            line: scan.line,
            kind: ItemKind::ScanList,
            name: scan.name.clone(),
            id: Some(scan.id.clone()),
            decimal_comma: scan.decimal_comma,
            diags,
        };
        let mut members = Vec::new();
        for (name, rx, tx) in &scan.members {
            if let Some(id) = channels.resolve(&mut row, scan.column, name, rx, tx) {
                members.push(id);
            }
        }
        lists.push(ScanList {
            id: scan.id.clone(),
            name: scan.name.clone(),
            channels: members,
            provenance: Some(Provenance {
                driver: super::DRIVER_ID.to_string(),
                file: scan.file.clone(),
                line: scan.line,
            }),
            extras: own_extras(scan.extras),
        });
    }
    lists
}
