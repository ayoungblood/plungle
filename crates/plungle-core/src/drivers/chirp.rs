//! Driver for CHIRP's CSV files (`chirp_generic`).
//!
//! CHIRP (https://chirpmyradio.com) programs hundreds of analog radios and can import and
//! export a plain CSV of its memories: one file, one row per channel. The format, its
//! vocabularies, and what is verified versus guessed are documented in
//! `docs/radios/chirp_generic.md`; read that first.
//!
//! CHIRP's CSV only holds analog (FM/AM) channels: no zones, scan lists, DMR or talkgroups.
//! Everything else in a codeplug is reported when generating, never silently dropped.
//!
//! * **Reading** finds the CHIRP file (any file name; CHIRP itself only requires `.csv`), finds
//!   the columns by header name, and turns each row into a channel. Tones are the tricky part:
//!   which of the six tone columns matter depends on the `Tone` and `CrossMode` columns (see
//!   [`tone_parts`]).
//! * **Writing** does the reverse and writes the columns CHIRP always writes, including the
//!   ones that are unused for the channel (with CHIRP's defaults, or what the import found there).
//! * Columns plungle's model has no field for (step, comment, D-STAR fields, ...) and the unused
//!   tone columns are kept in `extras["chirp_generic"]` of the channel, but only when they differ
//!   from CHIRP's default, so a same-driver round trip reproduces them.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use super::csv_util::{self, Record, Table};
use super::{Detection, Driver, DriverInfo, GenerateOptions, Limits, ParseOptions};
use crate::diagnostics::{Code, Diagnostic, Diagnostics, Fatal, ItemKind, Severity};
use crate::model::{
    AmSettings, Channel, ChannelScan, Codeplug, Extras, FmSettings, Id, IdAllocator, Mode,
    ModeKind, Provenance, TxPermit,
};
use crate::package::{File, FileSet};
use crate::text::{self, LineEnding, OutputEncoding, TextEncoding};
use crate::values::{CtcssTone, DcsCode, DcsPolarity, Frequency, Power, Squelch, Timeout, Tone};

/// The driver's id, also the key of its entries in `extras`.
pub const DRIVER_ID: &str = "chirp_generic";

/// Name of the generated file. CHIRP lets the user pick any name; this one says what it is.
const OUTPUT_FILE: &str = "chirp.csv";

/// Encoding assumed for input that is not UTF-8. CHIRP itself reads and writes UTF-8 (verified
/// in its source), but a CSV that was saved by a spreadsheet on Windows is usually Windows-1252.
const INPUT_FALLBACK_ENCODING: TextEncoding = TextEncoding::WINDOWS_1252;

/// Line ending of generated files: CHIRP writes with Python's `csv` module, whose default line
/// terminator is CRLF (the fixture has LF only because git normalized it; see CONTINUITY.md).
const LINE_ENDING: LineEnding = LineEnding::CrLf;

// Columns, in the order CHIRP writes them (`Memory.CSV_FORMAT` in chirp_common.py).
const LOCATION: &str = "Location";
const NAME: &str = "Name";
const FREQUENCY: &str = "Frequency";
const DUPLEX: &str = "Duplex";
const OFFSET: &str = "Offset";
const TONE: &str = "Tone";
const R_TONE: &str = "rToneFreq";
const C_TONE: &str = "cToneFreq";
const DTCS_CODE: &str = "DtcsCode";
const DTCS_POLARITY: &str = "DtcsPolarity";
const RX_DTCS_CODE: &str = "RxDtcsCode";
const CROSS_MODE: &str = "CrossMode";
const MODE: &str = "Mode";
const TSTEP: &str = "TStep";
const SKIP: &str = "Skip";
const POWER: &str = "Power";

const COLUMNS: [&str; 21] = [
    LOCATION,
    NAME,
    FREQUENCY,
    DUPLEX,
    OFFSET,
    TONE,
    R_TONE,
    C_TONE,
    DTCS_CODE,
    DTCS_POLARITY,
    RX_DTCS_CODE,
    CROSS_MODE,
    MODE,
    TSTEP,
    SKIP,
    POWER,
    "Comment",
    "URCALL",
    "RPT1CALL",
    "RPT2CALL",
    "DVCODE",
];

/// Columns copied through untouched (extras), with CHIRP's default for each.
const PASS_THROUGH: [(&str, &str); 6] = [
    (TSTEP, "5.00"),
    ("Comment", ""),
    ("URCALL", ""),
    ("RPT1CALL", ""),
    ("RPT2CALL", ""),
    ("DVCODE", ""),
];

// CHIRP's defaults for columns that are written even when the channel doesn't use them
// (`Memory.__init__` in chirp_common.py).
const DEFAULT_R_TONE: &str = "88.5";
const DEFAULT_C_TONE: &str = "88.5";
const DEFAULT_DTCS: &str = "023";
const DEFAULT_POLARITY: &str = "NN";
const DEFAULT_CROSS_MODE: &str = "Tone->Tone";
const DEFAULT_OFFSET: &str = "0.600000";

/// `split_to_offset` in chirp_common.py: a transmit frequency further than this from the receive
/// frequency is written as `split` (Offset = the TX frequency) instead of `+`/`-`.
const SPLIT_THRESHOLD: Frequency = Frequency::from_mhz(70);

/// How many names an aggregated message lists before saying "and N more".
const MAX_LISTED: usize = 8;

/// Longest piece of file content quoted in a message.
const MAX_QUOTED: usize = 60;

/// The CHIRP CSV driver. Stateless; see [`INFO`] for what it declares.
pub struct Chirp;

static INFO: DriverInfo = DriverInfo {
    id: DRIVER_ID,
    name: "CHIRP CSV",
    radios: &["Any analog radio CHIRP supports (untested)"],
    cps: "CHIRP next-20241108 (File > Export to CSV / Import from file)",
    can_parse: true,
    can_generate: true,
    limits: Limits {
        // FM and AM only. The CSV has no zones, scan lists or talkgroups, but those are reported
        // by `generate` (information) rather than limited here, as the OpenGD77 driver does.
        modes: &[ModeKind::Fm, ModeKind::Am],
        // CHIRP itself has no limits; the radio it programs does, and that is unknown here.
        frequency_ranges: &[],
        channels: None,
        channel_name_len: None,
        zones: None,
        zone_name_len: None,
        channels_per_zone: None,
        scan_lists: None,
        scan_list_name_len: None,
        channels_per_scan_list: None,
        talkgroups: None,
        talkgroup_name_len: None,
        talkgroup_lists: None,
        talkgroup_list_name_len: None,
        talkgroups_per_list: None,
        radio_ids: None,
        radio_id_name_len: None,
    },
    default_encoding: INPUT_FALLBACK_ENCODING,
    files: &[OUTPUT_FILE],
    export_instructions: "1. Open your radio's image in CHIRP (or download it from the radio).\n\
        2. Choose **File > Export to CSV...** and save the file.\n\
        3. Give plungle that `.csv` file (any file name works).",
    import_instructions: "1. Open your radio's image in CHIRP (or download it from the radio).\n\
        2. Choose **File > Import from file...** and select the generated `.csv` file.\n\
        3. In the import dialog, select the channels to import and the memory locations to \
        overwrite. Importing replaces what is in those locations.\n\
        4. Check the channels in CHIRP, then upload to the radio.",
};

impl Driver for Chirp {
    fn info(&self) -> &DriverInfo {
        &INFO
    }

    fn detect(&self, files: &FileSet) -> Detection {
        if csv_files(files).iter().any(|f| looks_like_chirp(f)) {
            Detection::Certain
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

/// Every `.csv` file in the package, shortest path first.
fn csv_files(files: &FileSet) -> Vec<&File> {
    let mut found: Vec<&File> = files
        .iter()
        .filter(|f| f.path.to_lowercase().ends_with(".csv"))
        .collect();
    found.sort_by(|a, b| (a.path.len(), &a.path).cmp(&(b.path.len(), &b.path)));
    found
}

/// The header row of a CHIRP file: the first line that is not blank and not a `#` comment
/// (CHIRP allows comment lines anywhere). A leading byte-order mark is ignored.
fn header_line(text: &str) -> Option<&str> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    text.lines()
        .find(|l| !l.trim().is_empty() && !is_comment(l))
}

fn is_comment(line: &str) -> bool {
    line.trim_start().starts_with('#')
}

/// CHIRP's own test (`find_csv_header`) is a header starting with `Location,`; this also wants a
/// `Frequency` column so other formats with a location column are not claimed.
fn looks_like_chirp(file: &File) -> bool {
    // Only the header matters; decoding errors just mean "not CHIRP".
    let mut scratch = Diagnostics::new();
    let Ok(decoded) = text::decode(
        &file.path,
        &file.bytes,
        INPUT_FALLBACK_ENCODING,
        None,
        &mut scratch,
    ) else {
        return false;
    };
    let Some(header) = header_line(&decoded.text) else {
        return false;
    };
    let fields: Vec<String> = header
        .split([',', ';'])
        .map(|f| f.trim().trim_matches('"').to_lowercase())
        .collect();
    fields.first().is_some_and(|f| f == "location") && fields.iter().any(|f| f == "frequency")
}

/// The file to read: the first CHIRP-looking `.csv`; failing that, a lone `.csv` (so a damaged
/// header is reported as missing columns rather than as "no file"). Other CSVs are mentioned.
fn choose_file<'a>(files: &'a FileSet, diags: &mut Diagnostics) -> Result<&'a File, Fatal> {
    let csvs = csv_files(files);
    let chosen = csvs
        .iter()
        .find(|f| looks_like_chirp(f))
        .or(if csvs.len() == 1 { csvs.first() } else { None })
        .copied();
    let Some(chosen) = chosen else {
        let found: Vec<&str> = files.iter().map(|f| f.path.as_str()).take(8).collect();
        let found = if found.is_empty() {
            "no files".to_string()
        } else {
            found.join(", ")
        };
        return Err(Diagnostic::new(
            Code::MissingFile,
            format!("no CHIRP CSV file was found in the files you gave plungle (found: {found})"),
        )
        .help(
            "In CHIRP choose File > Export to CSV, then give plungle that .csv file. Its first \
             column must be named Location.",
        )
        .into());
    };
    for other in csvs.iter().filter(|f| f.path != chosen.path) {
        diags.push(
            Diagnostic::new(
                Code::UnusedFile,
                format!(
                    "{} was not used; a CHIRP export is a single file and {} was read",
                    other.path, chosen.path
                ),
            )
            .file(&other.path),
        );
    }
    Ok(chosen)
}

fn parse_package(
    files: &FileSet,
    options: &ParseOptions,
    diags: &mut Diagnostics,
) -> Result<Codeplug, Fatal> {
    let file = choose_file(files, diags)?;
    let decoded = text::decode(
        &file.path,
        &file.bytes,
        INPUT_FALLBACK_ENCODING,
        options.encoding,
        diags,
    )?;
    // Comment lines are blanked rather than removed, so line numbers in messages stay right.
    let mut lines: Vec<&str> = decoded
        .text
        .lines()
        .map(|l| if is_comment(l) { "" } else { l })
        .collect();
    // `read_table` sniffs the delimiter from the first line, so a header that follows comment
    // lines is moved there; the rows keep their line numbers (only header messages say line 1).
    if let Some(header) = lines.iter().position(|l| !l.trim().is_empty())
        && header > 0
    {
        lines.swap(0, header);
    }
    let text = lines.join("\n");
    let mut codeplug = Codeplug {
        source: Some(DRIVER_ID.to_string()),
        ..Codeplug::default()
    };
    if let Some(table) = csv_util::read_table(&file.path, &text, diags) {
        codeplug.channels = parse_channels(&table, diags);
    }
    Ok(codeplug)
}

fn is_known_column(name: &str) -> bool {
    COLUMNS.iter().any(|c| csv_util::same_name(c, name))
}

fn parse_channels(table: &Table, diags: &mut Diagnostics) -> Vec<Channel> {
    if !csv_util::require_columns(table, &[NAME, FREQUENCY], diags) {
        return Vec::new();
    }
    let optional: Vec<&str> = COLUMNS
        .iter()
        .copied()
        .filter(|c| *c != NAME && *c != FREQUENCY)
        .collect();
    csv_util::report_missing_optional(
        table,
        &optional,
        "CHIRP's defaults are used for them",
        diags,
    );
    csv_util::report_unknown_columns(table, is_known_column, "CHIRP", diags);

    let mut ids = IdAllocator::new();
    let mut channels = Vec::new();
    for record in &table.records {
        let mut row = Row {
            table,
            record,
            name: String::new(),
            id: None,
            reported: HashSet::new(),
            diags: &mut *diags,
        };
        if let Some(channel) = parse_channel(&mut row, channels.len(), &mut ids) {
            channels.push(channel);
        }
    }
    channels
}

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

/// The row being read: where it came from (for diagnostics) and the diagnostics sink.
struct Row<'a> {
    table: &'a Table,
    record: &'a Record,
    name: String,
    id: Option<Id>,
    /// Messages already reported for this row (a DCS code shared by both directions is read twice).
    reported: HashSet<String>,
    diags: &'a mut Diagnostics,
}

impl<'a> Row<'a> {
    /// The trimmed text of a column; `None` if the file has no such column.
    fn get(&self, column: &str) -> Option<&'a str> {
        let index = self.table.find(column)?;
        Some(self.record.field(index).trim())
    }

    fn diag(&self, code: Code, column: &str, message: String) -> Diagnostic {
        let mut d = Diagnostic::new(code, message)
            .file(&self.table.file)
            .line(self.record.line);
        if !column.is_empty() {
            d = d.column(column);
        }
        if let Some(id) = &self.id {
            d = d.item(ItemKind::Channel, id.as_str(), &self.name);
        }
        d
    }

    /// Numbers with a decimal comma (`;`-delimited files) are read as if they had a point.
    fn number(&self, raw: &str) -> String {
        if self.table.decimal_comma() {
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
                if !self.reported.insert(format!("{column}: {problem}")) {
                    return default;
                }
                let shown = if raw.is_empty() {
                    "(empty)".to_string()
                } else {
                    shorten(raw)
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

    /// Reports that the whole row is not read because of `problem` in `column`.
    fn skip(&mut self, severity: Severity, column: &str, problem: &str, help: &str) {
        let who = if self.name.is_empty() {
            "A row".to_string()
        } else {
            format!("\"{}\"", shorten(&self.name))
        };
        let d = csv_util::with_severity(
            self.diag(
                Code::RecordSkipped,
                column,
                format!("{who} was skipped: {}", shorten(problem)),
            )
            .help(help),
            severity,
        );
        self.diags.push(d);
    }
}

/// Reads one row. A row without a usable frequency, duplex, or a mode plungle can't represent is
/// skipped (never guess what a transmitter does); any other bad value is replaced by a safe
/// default and reported.
fn parse_channel(row: &mut Row, position: usize, ids: &mut IdAllocator) -> Option<Channel> {
    // The name is the one column that is not trimmed.
    let name = row
        .table
        .find(NAME)
        .map_or("", |i| row.record.field(i))
        .to_string();
    row.name = name.clone();

    // Part 1: the fields without which the row is meaningless or unsafe.
    let mode_text = row.get(MODE).unwrap_or("");
    let bandwidth = match mode_text.to_ascii_uppercase().as_str() {
        "" | "FM" => Some(FmSettings::WIDE),
        "NFM" => Some(FmSettings::NARROW),
        "AM" => None,
        _ => {
            // Not an error in the file: it is a channel for a kind of radio plungle doesn't model.
            row.skip(
                Severity::Warning,
                MODE,
                &format!("mode {mode_text} is not FM, NFM or AM"),
                "plungle only converts analog FM and AM channels from CHIRP files (no D-STAR, SSB, CW, ...).",
            );
            return None;
        }
    };
    let raw_frequency = row.get(FREQUENCY).unwrap_or("");
    let rx = match Frequency::parse_mhz(&row.number(raw_frequency)) {
        Ok(f) if f.hz() > 0 => f,
        other => {
            let problem = match other {
                Err(e) => e.0,
                Ok(_) => "the frequency is zero".to_string(),
            };
            row.skip(
                Severity::Error,
                FREQUENCY,
                &problem,
                "Frequencies are in MHz, for example 146.520000. plungle never guesses a frequency; fix it in CHIRP and export again.",
            );
            return None;
        }
    };
    let duplex = row.get(DUPLEX).unwrap_or("");
    let raw_offset = row.get(OFFSET).unwrap_or("");
    let (tx, rx_only) = match read_duplex(row, rx, duplex, raw_offset) {
        Ok(result) => result,
        Err((column, problem)) => {
            row.skip(
                Severity::Error,
                column,
                &problem,
                "Duplex is blank, +, -, split or off. plungle never guesses a transmit frequency; fix it in CHIRP and export again.",
            );
            return None;
        }
    };
    row.id = Some(ids.allocate(&name, "ch"));

    // Part 2: everything else has a safe fallback. `extras` collects what the model can't hold.
    let mut extras: BTreeMap<String, String> = BTreeMap::new();
    if let Some(raw) = row.get(LOCATION) {
        let parsed = raw
            .parse::<u64>()
            .map_err(|_| format!("\"{raw}\" is not a memory number"));
        let help = "Location is the CHIRP memory number, a whole number.";
        let location = row.soft(
            LOCATION,
            raw,
            parsed,
            position as u64,
            "the row's position",
            help,
        );
        if location != position as u64 {
            extras.insert(LOCATION.to_string(), location.to_string());
        }
    }
    // Offset is only meaningful with + - split; with simplex and off it is whatever CHIRP had.
    if matches!(duplex, "" | "off") {
        keep(row, &mut extras, OFFSET, DEFAULT_OFFSET);
    }
    // `split` is also what the file says when the TX frequency is within 70 MHz; keep the spelling.
    if duplex == "split" && duplex_for(rx, tx) != Duplex::Split {
        extras.insert(DUPLEX.to_string(), "split".to_string());
    }
    for (column, default) in PASS_THROUGH {
        keep(row, &mut extras, column, default);
    }

    let power = parse_power_cell(row, &mut extras);
    let mut scan = ChannelScan::default();
    match row.get(SKIP).unwrap_or("") {
        "" => {}
        "S" => scan.skip_all = true,
        "P" => {
            extras.insert(SKIP.to_string(), "P".to_string());
        }
        other => {
            row.soft(
                SKIP,
                other,
                Err::<(), _>(format!("\"{other}\" is not blank, S or P")),
                (),
                "no skip",
                "Skip is blank (scan it), S (skip it) or P (priority).",
            );
        }
    }

    let mode = match bandwidth {
        None => {
            keep_am_tone_columns(row, &mut extras);
            Mode::Am(AmSettings::default())
        }
        Some(bandwidth) => {
            let (tx_tone, rx_tone) = read_tones(row, &mut extras);
            Mode::Fm(FmSettings {
                bandwidth,
                squelch: Squelch::Default,
                rx_tone,
                tx_tone,
            })
        }
    };
    // Unknown columns travel along (empty ones are not worth keeping).
    for (i, header) in row.table.header().iter().enumerate() {
        let value = row.record.field(i);
        if !header.trim().is_empty() && !is_known_column(header) && !value.is_empty() {
            extras.insert(header.trim().to_string(), value.to_string());
        }
    }

    let id = row.id.clone()?;
    Some(Channel {
        id,
        name,
        rx_frequency: rx,
        tx_frequency: tx,
        rx_only,
        power,
        tx_timeout: Timeout::Default,
        tx_permit: TxPermit::Always,
        scan,
        mode,
        provenance: Some(Provenance {
            driver: DRIVER_ID.to_string(),
            file: row.table.file.clone(),
            line: row.record.line,
        }),
        extras: own_extras(extras),
    })
}

/// Keeps a column's value in `extras` if the file has the column and it differs from the default.
fn keep(row: &Row, extras: &mut BTreeMap<String, String>, column: &str, default: &str) {
    if let Some(value) = row.get(column)
        && value != default
    {
        extras.insert(column.to_string(), value.to_string());
    }
}

/// Wraps a driver's extras in the model's `driver id -> (field -> value)` shape.
fn own_extras(values: BTreeMap<String, String>) -> Extras {
    let mut extras = Extras::new();
    if !values.is_empty() {
        extras.insert(DRIVER_ID.to_string(), values);
    }
    extras
}

/// One of this driver's extras of a channel.
fn extra<'a>(channel: &'a Channel, key: &str) -> Option<&'a str> {
    channel.extras.get(DRIVER_ID)?.get(key).map(String::as_str)
}

/// The transmit frequency and receive-only flag for a Duplex/Offset pair. `Err`: the column and
/// what is wrong.
fn read_duplex(
    row: &Row,
    rx: Frequency,
    duplex: &str,
    raw_offset: &str,
) -> Result<(Frequency, bool), (&'static str, String)> {
    let offset = || {
        Frequency::parse_mhz(&row.number(raw_offset))
            .map_err(|e| (OFFSET, format!("Offset: {}", e.0)))
    };
    let out_of_range = || {
        (
            OFFSET,
            "the offset would make the transmit frequency negative".to_string(),
        )
    };
    match duplex {
        "" => Ok((rx, false)),
        // `off`: CHIRP's "do not transmit". The offset is not a frequency here.
        "off" => Ok((rx, true)),
        "+" => rx
            .hz()
            .checked_add(offset()?.hz())
            .map(|hz| (Frequency::from_hz(hz), false))
            .ok_or_else(out_of_range),
        "-" => rx
            .hz()
            .checked_sub(offset()?.hz())
            .filter(|hz| *hz > 0)
            .map(|hz| (Frequency::from_hz(hz), false))
            .ok_or_else(out_of_range),
        // `split`: the Offset column holds the transmit frequency itself.
        "split" => Ok((offset().and_then(positive)?, false)),
        other => Err((
            DUPLEX,
            format!("Duplex \"{other}\" is not blank, +, -, split or off"),
        )),
    }
}

fn positive(f: Frequency) -> Result<Frequency, (&'static str, String)> {
    if f.hz() > 0 {
        Ok(f)
    } else {
        Err((OFFSET, "the transmit frequency is zero".to_string()))
    }
}

/// `Power`: a wattage (`50W`, `5.0W`, `0.5W`, or a bare number), blank, or a radio-specific label
/// (`Low`, `High`, ...) that is kept for same-driver output and read as the default power.
fn parse_power_cell(row: &mut Row, extras: &mut BTreeMap<String, String>) -> Power {
    let raw = row.get(POWER).unwrap_or("");
    if raw.is_empty() {
        return Power::Default;
    }
    if let Some(mw) = parse_milliwatts(&row.number(raw)) {
        return Power::Milliwatts(mw);
    }
    let d = row
        .diag(
            Code::UnsupportedFeature,
            POWER,
            format!(
                "Power \"{}\" is not a wattage, so the power level is unknown; it is treated as the default power, and a target radio will use its own default or lowest level",
                shorten(raw)
            ),
        )
        .help("CHIRP uses radio-specific power names such as Low and High. Set a wattage (for example 5W) in CHIRP if you want a fixed power in the converted codeplug.");
    row.diags.push(d);
    extras.insert(POWER.to_string(), raw.to_string());
    Power::Default
}

/// "50W", "5.0W", "0.5 W", "12" → milliwatts, exactly (CHIRP's `parse_power`). `None` for anything
/// else, and for zero.
fn parse_milliwatts(text: &str) -> Option<u32> {
    let t = text.trim();
    let t = t.strip_suffix(['W', 'w']).unwrap_or(t).trim_end();
    let (whole, fraction) = t.split_once('.').unwrap_or((t, ""));
    let digits = |s: &str| s.chars().all(|c| c.is_ascii_digit());
    if (whole.is_empty() && fraction.is_empty()) || !digits(whole) || !digits(fraction) {
        return None;
    }
    let fraction = fraction.trim_end_matches('0');
    if fraction.len() > 3 {
        return None;
    }
    let whole: u32 = if whole.is_empty() {
        0
    } else {
        whole.parse().ok()?
    };
    let milli: u32 = format!("{fraction:0<3}").parse().ok()?;
    let total = whole.checked_mul(1000)?.checked_add(milli)?;
    (total > 0).then_some(total)
}

// --- tones -----------------------------------------------------------------------------------

/// One direction (transmit or receive) of a channel's tone setting, as the CSV spells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    /// No tone or code.
    Off,
    /// A CTCSS tone held in this column.
    Ctcss(&'static str),
    /// A DCS code held in `code`; `polarity` is the index (0 = transmit, 1 = receive) of the
    /// letter in `DtcsPolarity` that says whether it is normal (`N`) or reversed (`R`).
    Dcs { code: &'static str, polarity: usize },
}

/// The (transmit, receive) tone parts for a `Tone` column value and a `CrossMode` value.
///
/// | Tone | transmit | receive |
/// | --- | --- | --- |
/// | (blank) | none | none |
/// | `Tone` | `rToneFreq` | none |
/// | `TSQL` | `cToneFreq` | the same `cToneFreq` |
/// | `DTCS` | `DtcsCode` | the same `DtcsCode` |
/// | `Cross` | per CrossMode `tx->rx`: `Tone` = `rToneFreq`, `DTCS` = `DtcsCode`, blank = none | `Tone` = `cToneFreq`, `DTCS` = `RxDtcsCode`, blank = none |
///
/// `TSQL-R` and `DTCS-R` (reverse tone squelch) exist in CHIRP but not in plungle's model.
fn tone_parts(tone_mode: &str, cross_mode: &str) -> Result<(Part, Part), String> {
    match tone_mode {
        "" => Ok((Part::Off, Part::Off)),
        "Tone" => Ok((Part::Ctcss(R_TONE), Part::Off)),
        "TSQL" => Ok((Part::Ctcss(C_TONE), Part::Ctcss(C_TONE))),
        "DTCS" => Ok((
            Part::Dcs {
                code: DTCS_CODE,
                polarity: 0,
            },
            Part::Dcs {
                code: DTCS_CODE,
                polarity: 1,
            },
        )),
        "Cross" => {
            let bad = || {
                format!(
                    "CrossMode \"{cross_mode}\" is not one of the CHIRP cross modes (for example Tone->Tone or DTCS->)"
                )
            };
            let (tx, rx) = cross_mode.split_once("->").ok_or_else(bad)?;
            let tx = match tx {
                "" => Part::Off,
                "Tone" => Part::Ctcss(R_TONE),
                "DTCS" => Part::Dcs {
                    code: DTCS_CODE,
                    polarity: 0,
                },
                _ => return Err(bad()),
            };
            let rx = match rx {
                "" => Part::Off,
                "Tone" => Part::Ctcss(C_TONE),
                "DTCS" => Part::Dcs {
                    code: RX_DTCS_CODE,
                    polarity: 1,
                },
                _ => return Err(bad()),
            };
            if tx == Part::Off && rx == Part::Off {
                return Err(bad());
            }
            Ok((tx, rx))
        }
        other => Err(format!(
            "Tone mode \"{other}\" is not blank, Tone, TSQL, DTCS or Cross"
        )),
    }
}

/// plungle's AM channels have no tones, so an AM row's tone columns are kept as they are (for a
/// same-driver round trip), and a tone mode other than blank is reported: it will not be used.
fn keep_am_tone_columns(row: &mut Row, extras: &mut BTreeMap<String, String>) {
    for (column, default) in [
        (TONE, ""),
        (R_TONE, DEFAULT_R_TONE),
        (C_TONE, DEFAULT_C_TONE),
        (DTCS_CODE, DEFAULT_DTCS),
        (DTCS_POLARITY, DEFAULT_POLARITY),
        (RX_DTCS_CODE, DEFAULT_DTCS),
        (CROSS_MODE, DEFAULT_CROSS_MODE),
    ] {
        keep(row, extras, column, default);
    }
    let tone_mode = row.get(TONE).unwrap_or("");
    if !tone_mode.is_empty() {
        let d = row
            .diag(
                Code::UnsupportedFeature,
                TONE,
                format!(
                    "This AM channel has tone mode \"{}\"; AM channels have no tones in plungle, so it is ignored when converting to other radios",
                    shorten(tone_mode)
                ),
            )
            .help("The tone settings are kept for CHIRP output only.");
        row.diags.push(d);
    }
}

/// Reads the (transmit, receive) tones of the row, and keeps the values of unused tone columns
/// that differ from CHIRP's defaults in `extras`.
fn read_tones(
    row: &mut Row,
    extras: &mut BTreeMap<String, String>,
) -> (Option<Tone>, Option<Tone>) {
    let tone_mode = row.get(TONE).unwrap_or("");
    let cross_mode = row.get(CROSS_MODE).unwrap_or("");
    let parts = row.soft(
        TONE,
        tone_mode,
        tone_parts(tone_mode, cross_mode),
        (Part::Off, Part::Off),
        "no tone",
        "Tone is blank, Tone, TSQL, DTCS or Cross. Reverse tone squelch (TSQL-R, DTCS-R) cannot be converted.",
    );
    let polarity = row
        .get(DTCS_POLARITY)
        .unwrap_or(DEFAULT_POLARITY)
        .to_string();
    let tx = read_part(row, parts.0, &polarity);
    let rx = read_part(row, parts.1, &polarity);

    // Unused columns: remember what CHIRP had there, so writing it back changes nothing.
    let used = |column: &str| {
        [parts.0, parts.1].iter().any(|p| match p {
            Part::Ctcss(c) => *c == column,
            Part::Dcs { code, .. } => *code == column,
            Part::Off => false,
        })
    };
    for (column, default) in [
        (R_TONE, DEFAULT_R_TONE),
        (C_TONE, DEFAULT_C_TONE),
        (DTCS_CODE, DEFAULT_DTCS),
        (RX_DTCS_CODE, DEFAULT_DTCS),
    ] {
        if !used(column)
            && let Some(value) = row.get(column)
            && value != default
        {
            extras.insert(column.to_string(), value.to_string());
        }
    }
    // Each letter of DtcsPolarity belongs to one direction; keep the string if a letter that
    // is not used says something other than the default `N`.
    let letter_used = |index: usize| {
        [parts.0, parts.1]
            .iter()
            .any(|p| matches!(p, Part::Dcs { polarity, .. } if *polarity == index))
    };
    if (0..2).any(|i| !letter_used(i) && polarity.chars().nth(i).is_some_and(|l| l != 'N')) {
        extras.insert(DTCS_POLARITY.to_string(), polarity);
    }
    if tone_mode != "Cross"
        && let Some(value) = row.get(CROSS_MODE)
        && value != DEFAULT_CROSS_MODE
    {
        extras.insert(CROSS_MODE.to_string(), value.to_string());
    }
    (tx, rx)
}

fn read_part(row: &mut Row, part: Part, polarity: &str) -> Option<Tone> {
    match part {
        Part::Off => None,
        Part::Ctcss(column) => {
            let raw = row.get(column).unwrap_or("");
            let parsed = CtcssTone::parse_hz(&row.number(raw))
                .map(|t| Some(Tone::Ctcss(t)))
                .map_err(|e| e.0);
            row.soft(
                column,
                raw,
                parsed,
                None,
                "no tone",
                "Tones are CTCSS frequencies in Hz, for example 100.0.",
            )
        }
        Part::Dcs {
            code,
            polarity: index,
        } => {
            // A bad polarity letter means the code's meaning is unknown: no tone, not a guess.
            let letter = polarity.chars().nth(index);
            let parsed = match letter {
                Some('N') => Ok(Some(DcsPolarity::Normal)),
                Some('R') => Ok(Some(DcsPolarity::Inverted)),
                _ => Err(format!(
                    "\"{polarity}\" is not NN, NR, RN or RR (N normal, R reversed)"
                )),
            };
            let help = "DtcsPolarity is NN, NR, RN or RR (N normal, R reversed).";
            let polarity = row.soft(DTCS_POLARITY, polarity, parsed, None, "no tone", help)?;
            let raw = row.get(code).unwrap_or("");
            let parsed = DcsCode::new(raw, polarity)
                .map(|c| Some(Tone::Dcs(c)))
                .map_err(|e| e.0);
            row.soft(
                code,
                raw,
                parsed,
                None,
                "no tone",
                "DCS codes are three octal digits such as 023.",
            )
        }
    }
}

// =============================================================================================
// Writing
// =============================================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Duplex {
    Simplex,
    Plus,
    Minus,
    Split,
}

/// The duplex CHIRP itself would choose for these frequencies (`split_to_offset`).
fn duplex_for(rx: Frequency, tx: Frequency) -> Duplex {
    if tx == rx {
        Duplex::Simplex
    } else if tx.abs_diff(rx) > SPLIT_THRESHOLD {
        Duplex::Split
    } else if tx > rx {
        Duplex::Plus
    } else {
        Duplex::Minus
    }
}

fn generate_package(codeplug: &Codeplug, diags: &mut Diagnostics) -> FileSet {
    let channels = plan_channels(codeplug, diags);
    report_unsupported_data(codeplug, &channels, diags);
    let locations = plan_locations(&channels, diags);

    // Columns the model doesn't know travel at the end of each row.
    let mut extra_columns: BTreeSet<String> = BTreeSet::new();
    for (channel, _) in &channels {
        if let Some(own) = channel.extras.get(DRIVER_ID) {
            extra_columns.extend(own.keys().filter(|k| !is_known_column(k)).cloned());
        }
    }
    let mut header: Vec<String> = COLUMNS.iter().map(|c| c.to_string()).collect();
    header.extend(extra_columns.iter().cloned());

    let eol = LINE_ENDING.as_str();
    let mut text = csv_util::format_record(&header, ',');
    text.push_str(eol);
    for ((channel, name), location) in channels.iter().zip(&locations) {
        let mut row = channel_row(channel, name, *location, diags);
        for column in &extra_columns {
            row.push(extra(channel, column).unwrap_or_default().to_string());
        }
        text.push_str(&csv_util::format_record(&row, ','));
        text.push_str(eol);
    }
    // UTF-8 without BOM, as CHIRP writes it; every character is representable.
    let output = OutputEncoding {
        encoding: TextEncoding::UTF_8,
        bom: false,
    };
    let mut files = FileSet::new();
    files.put(OUTPUT_FILE, text::encode(OUTPUT_FILE, &text, output, diags));
    files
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

/// The channels CHIRP can hold, each with its final name. DMR channels (the only other mode in the
/// model) are left out and reported in one message.
fn plan_channels<'a>(
    codeplug: &'a Codeplug,
    diags: &mut Diagnostics,
) -> Vec<(&'a Channel, String)> {
    let mut written = Vec::new();
    let mut dropped: Vec<String> = Vec::new();
    for channel in &codeplug.channels {
        if matches!(channel.mode, Mode::Dmr(_)) {
            dropped.push(channel.name.clone());
        } else {
            written.push(channel);
        }
    }
    if !dropped.is_empty() {
        diags.push(
            Diagnostic::new(
                Code::ItemDropped,
                format!(
                    "{} DMR channel(s) were left out: CHIRP only has analog FM and AM channels ({})",
                    dropped.len(),
                    list_some(&dropped)
                ),
            )
            .file(OUTPUT_FILE)
            .help("Convert DMR channels to a radio and CPS that support DMR (for example OpenGD77 or Anytone)."),
        );
    }
    written
        .into_iter()
        .map(|channel| {
            let name = clean_name(channel, diags);
            (channel, name)
        })
        .collect()
}

/// CHIRP has no name limit or reserved names. Only line breaks and other control characters are
/// replaced, because plungle reads one row per line.
fn clean_name(channel: &Channel, diags: &mut Diagnostics) -> String {
    let name: String = channel
        .name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if name != channel.name {
        diags.push(
            Diagnostic::new(
                Code::NameRenamed,
                "The channel name contains line breaks or control characters, which a CSV file cannot hold; they were replaced with spaces",
            )
            .item(ItemKind::Channel, channel.id.as_str(), &channel.name)
            .field("name")
            .change(&channel.name, &name),
        );
    }
    name
}

/// The `Location` (memory number) of each written channel: the one kept from a CHIRP import, else
/// the channel's position counted from 0 (as CHIRP's own CSV does in the fixture). If the numbers
/// would clash (channels added or removed since the import), all are numbered by position.
fn plan_locations(channels: &[(&Channel, String)], diags: &mut Diagnostics) -> Vec<u64> {
    let by_position: Vec<u64> = (0..channels.len() as u64).collect();
    let wanted: Vec<u64> = channels
        .iter()
        .zip(&by_position)
        .map(|((channel, _), position)| {
            extra(channel, LOCATION)
                .and_then(|l| l.parse().ok())
                .unwrap_or(*position)
        })
        .collect();
    let distinct: HashSet<&u64> = wanted.iter().collect();
    if distinct.len() == wanted.len() {
        return wanted;
    }
    diags.push(csv_util::with_severity(
        Diagnostic::new(
            Code::ValueChanged,
            "Memory numbers kept from the CHIRP file would clash with each other, so the channels were numbered from 0 in order",
        )
        .file(OUTPUT_FILE)
        .column(LOCATION)
        .help("CHIRP asks where to put imported channels, so the numbers rarely matter."),
        Severity::Info,
    ));
    by_position
}

/// Data a CHIRP CSV cannot hold, reported once each (information: nothing that affects what the
/// radio transmits on is lost).
fn report_unsupported_data(
    codeplug: &Codeplug,
    channels: &[(&Channel, String)],
    diags: &mut Diagnostics,
) {
    let counts = [
        ("zone", codeplug.zones.len()),
        ("scan list", codeplug.scan_lists.len()),
        ("talkgroup", codeplug.talkgroups.len()),
        ("talkgroup list", codeplug.talkgroup_lists.len()),
        ("radio ID", codeplug.radio_ids.len()),
    ];
    let lost: Vec<String> = counts
        .iter()
        .filter(|(_, n)| *n > 0)
        .map(|(noun, n)| format!("{n} {noun}(s)"))
        .collect();
    if !lost.is_empty() {
        diags.push(
            Diagnostic::new(
                Code::DataNotWritten,
                format!(
                    "The CHIRP CSV format has no zones, scan lists, talkgroups or radio IDs; {} were not written",
                    lost.join(", ")
                ),
            )
            .help("Set these up in the radio's own programming software."),
        );
    }
    let squelch_or_timeout = channels
        .iter()
        .filter(|(c, _)| {
            matches!(c.tx_timeout, Timeout::Seconds(_))
                || matches!(&c.mode, Mode::Fm(fm) if matches!(fm.squelch, Squelch::Percent(_)))
        })
        .count();
    if squelch_or_timeout > 0 {
        diags.push(Diagnostic::new(
            Code::DataNotWritten,
            format!("The CHIRP CSV format has no squelch level or transmit timeout; they were not written for {squelch_or_timeout} channel(s)"),
        ));
    }
    let zone_skips = channels
        .iter()
        .filter(|(c, _)| c.scan.skip_zone && !c.scan.skip_all)
        .count();
    if zone_skips > 0 {
        diags.push(Diagnostic::new(
            Code::DataNotWritten,
            format!("CHIRP has no zones, so the zone skip setting was not written for {zone_skips} channel(s)"),
        ));
    }
}

/// A "value changed" warning for a channel, located at the channel and the CSV column.
fn changed(
    channel: &Channel,
    column: &str,
    field: &str,
    message: String,
    before: &str,
    after: &str,
) -> Diagnostic {
    Diagnostic::new(Code::ValueChanged, message)
        .file(OUTPUT_FILE)
        .column(column)
        .item(ItemKind::Channel, channel.id.as_str(), &channel.name)
        .field(field)
        .change(before, after)
}

/// All cells of one row, in [`COLUMNS`] order.
fn channel_row(
    channel: &Channel,
    name: &str,
    location: u64,
    diags: &mut Diagnostics,
) -> Vec<String> {
    let rx = channel.rx_frequency;
    let (duplex, offset) = duplex_cells(channel);
    if channel.rx_only && channel.tx_frequency != rx {
        diags.push(
            Diagnostic::new(
                Code::DataNotWritten,
                "CHIRP cannot store the transmit frequency of a receive-only channel (Duplex off); it was not written",
            )
            .file(OUTPUT_FILE)
            .column(DUPLEX)
            .item(ItemKind::Channel, channel.id.as_str(), &channel.name)
            .field("tx_frequency")
            .change(channel.tx_frequency.to_string(), "none"),
        );
    }
    let tones = tone_cells(channel);
    let (mode, bandwidth_note) = match &channel.mode {
        Mode::Fm(fm) if fm.bandwidth >= FmSettings::WIDE => ("FM", None),
        Mode::Fm(fm) => (
            "NFM",
            (fm.bandwidth != FmSettings::NARROW).then_some(fm.bandwidth),
        ),
        _ => ("AM", None),
    };
    if let Some(bandwidth) = bandwidth_note {
        diags.push(changed(
            channel,
            MODE,
            "bandwidth",
            format!("CHIRP only has 12.5 kHz (NFM) and 25 kHz (FM) channels; NFM is used for {bandwidth}"),
            &bandwidth.to_string(),
            "12.5 kHz",
        ));
    }
    if channel.tx_permit != TxPermit::Always {
        diags.push(
            Diagnostic::new(
                Code::ValueChanged,
                "The CHIRP CSV has no TX permit / busy lock setting; the channel will transmit whenever you press PTT",
            )
            .file(OUTPUT_FILE)
            .item(ItemKind::Channel, channel.id.as_str(), &channel.name)
            .field("tx_permit")
            .change(permit_words(channel.tx_permit), "always")
            .help("Check the channel on the radio before transmitting."),
        );
    }
    let skip = if channel.scan.skip_all {
        "S"
    } else if extra(channel, SKIP) == Some("P") {
        "P"
    } else {
        ""
    };

    let mut row = vec![
        location.to_string(),
        name.to_string(),
        rx.format_mhz(6),
        duplex.to_string(),
        offset,
    ];
    row.extend(tones);
    row.push(mode.to_string());
    for (column, default) in PASS_THROUGH.iter().take(1) {
        row.push(extra(channel, column).unwrap_or(default).to_string());
    }
    row.push(skip.to_string());
    row.push(power_cell(channel));
    for (column, default) in PASS_THROUGH.iter().skip(1) {
        row.push(extra(channel, column).unwrap_or(default).to_string());
    }
    row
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

/// The `Duplex` and `Offset` cells.
fn duplex_cells(channel: &Channel) -> (&'static str, String) {
    let rx = channel.rx_frequency;
    let tx = channel.tx_frequency;
    // Offset is not used with simplex and off; keep what CHIRP had there.
    let unused_offset = || extra(channel, OFFSET).unwrap_or(DEFAULT_OFFSET).to_string();
    if channel.rx_only {
        return ("off", unused_offset());
    }
    let duplex = if extra(channel, DUPLEX) == Some("split") {
        Duplex::Split
    } else {
        duplex_for(rx, tx)
    };
    match duplex {
        Duplex::Simplex => ("", unused_offset()),
        Duplex::Plus => ("+", tx.abs_diff(rx).format_mhz(6)),
        Duplex::Minus => ("-", tx.abs_diff(rx).format_mhz(6)),
        Duplex::Split => ("split", tx.format_mhz(6)),
    }
}

/// The `Power` cell in CHIRP's own style: whole watts from 10 W up (`50W`), otherwise one decimal
/// (`5.0W`, `0.5W`). Powers that style cannot show exactly keep their decimals (`0.25W`); CHIRP
/// reads those. No power: blank, or the radio-specific label an import found there.
fn power_cell(channel: &Channel) -> String {
    let mw = match channel.power {
        Power::Milliwatts(mw) if mw > 0 => mw,
        _ => return extra(channel, POWER).unwrap_or_default().to_string(),
    };
    let (whole, milli) = (mw / 1000, mw % 1000);
    if milli == 0 {
        return if whole >= 10 {
            format!("{whole}W")
        } else {
            format!("{whole}.0W")
        };
    }
    let decimals = format!("{milli:03}");
    format!("{whole}.{}W", decimals.trim_end_matches('0'))
}

/// The seven tone cells (`Tone` through `CrossMode`, in column order, `DtcsPolarity` included).
fn tone_cells(channel: &Channel) -> Vec<String> {
    let (tx, rx) = match &channel.mode {
        Mode::Fm(fm) => (fm.tx_tone, fm.rx_tone),
        _ => (None, None),
    };
    // Start from CHIRP's defaults (or what the import found in the unused columns); the columns
    // the channel does use are filled in below.
    let value = |column: &str, default: &str| extra(channel, column).unwrap_or(default).to_string();
    let mut r_tone = value(R_TONE, DEFAULT_R_TONE);
    let mut c_tone = value(C_TONE, DEFAULT_C_TONE);
    let mut dtcs = value(DTCS_CODE, DEFAULT_DTCS);
    let mut rx_dtcs = value(RX_DTCS_CODE, DEFAULT_DTCS);
    let mut cross = value(CROSS_MODE, DEFAULT_CROSS_MODE);
    let kept_polarity = value(DTCS_POLARITY, DEFAULT_POLARITY);
    let mut polarity: Vec<char> = kept_polarity.chars().collect();
    polarity.resize(2, 'N');
    let letter = |p: DcsPolarity| match p {
        DcsPolarity::Normal => 'N',
        DcsPolarity::Inverted => 'R',
    };

    let tone_mode = match (tx, rx) {
        // An AM channel has no tones; write back the tone mode an import found on it.
        (None, None) if matches!(channel.mode, Mode::Am(_)) => extra(channel, TONE).unwrap_or(""),
        (None, None) => "",
        (Some(Tone::Ctcss(t)), None) => {
            r_tone = t.format_hz();
            "Tone"
        }
        (Some(Tone::Ctcss(a)), Some(Tone::Ctcss(b))) if a == b => {
            c_tone = a.format_hz();
            "TSQL"
        }
        (Some(Tone::Dcs(a)), Some(Tone::Dcs(b))) if a.octal() == b.octal() => {
            dtcs = a.octal();
            polarity = vec![letter(a.polarity()), letter(b.polarity())];
            "DTCS"
        }
        _ => {
            let mut side = |tone: Option<Tone>,
                            ctcss: &mut String,
                            code: &mut String,
                            index: usize| match tone {
                None => "",
                Some(Tone::Ctcss(t)) => {
                    *ctcss = t.format_hz();
                    "Tone"
                }
                Some(Tone::Dcs(c)) => {
                    *code = c.octal();
                    if let Some(slot) = polarity.get_mut(index) {
                        *slot = letter(c.polarity());
                    }
                    "DTCS"
                }
            };
            // Transmit uses rToneFreq/DtcsCode, receive uses cToneFreq/RxDtcsCode.
            let tx_part = side(tx, &mut r_tone, &mut dtcs, 0);
            let rx_part = side(rx, &mut c_tone, &mut rx_dtcs, 1);
            cross = format!("{tx_part}->{rx_part}");
            "Cross"
        }
    };
    vec![
        tone_mode.to_string(),
        r_tone,
        c_tone,
        dtcs,
        polarity.into_iter().collect(),
        rx_dtcs,
        cross,
    ]
}
