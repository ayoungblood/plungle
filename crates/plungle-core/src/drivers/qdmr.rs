//! Drivers for qdmr's "extensible codeplug" YAML.
//!
//! qdmr and its command-line tool `dmrconf` save a codeplug as a YAML file; the RadioFoundry
//! Codeplug Editor opens and saves the same file, plus an optional `radioFoundry` block that
//! holds what qdmr has no key for. The format is documented by RadioFoundry at
//! <https://radiofoundry.org/docs/spec/qdmr-yaml.html>; the fixtures are real qdmr 0.11.2 exports
//! (`fixtures/qdmr/`), files saved by the RadioFoundry Codeplug Editor and two hand-written
//! RadioFoundry examples (`fixtures/radiofoundry/`).
//!
//! This module holds what the dialects of the format have in common; [`read`] and [`write`] hold
//! the conversion, [`yaml`] the YAML reading and writing. A [`Dialect`] says what differs
//! between programs that use the format (limits, names, what the program ignores): there is one
//! `Dialect` value, and one driver, for [`RadioFoundry`] and one for plain [`Qdmr`].
//!
//! Data the shared model has no field for is kept in `extras[<driver id>]` as YAML text so a
//! round trip through the same driver reproduces it. The two drivers have different ids, so
//! extras never cross between them: converting `qdmr` to `radiofoundry` (or back) goes through
//! the model and drops what the model cannot hold (the `radioFoundry` block, settings, ...).
//! Keys:
//!
//! * codeplug: `version`; `settings.<key>` for each `settings` entry except `defaultID`; each
//!   other top-level section under its own name (`positioning`, `roaming`, `commercial`, `sms`,
//!   `radioFoundry`, ...); `contacts.dtmf` (DTMF contacts, as a list of maps).
//! * channel: `id` (the element id, so ids inside `radioFoundry` blocks stay valid), `power` (a
//!   level name, which has no wattage), `openGD77.<key>` (only when not the default), and every
//!   key plungle does not model under its own name (`vox`, `aprs`, `radioFoundry`, ...).
//! * contact: `openGD77.<key>` and unmodeled keys; scan list: unmodeled keys.

pub mod read;
pub mod write;
pub mod yaml;

use super::{Detection, Driver, DriverInfo, GenerateOptions, Limits, ParseOptions};
use crate::diagnostics::{Diagnostics, Fatal};
use crate::model::{Codeplug, ModeKind};
use crate::package::{File, FileSet};
use crate::text::{self, TextEncoding};
use crate::values::Frequency;

/// What differs between the programs that read and write qdmr YAML.
pub struct Dialect {
    pub info: DriverInfo,
    /// The program drops each channel's TX admit criterion (so the radio always transmits).
    pub ignores_admit: bool,
    /// The program drops scan lists, so they are written (qdmr reads them) but never reach a
    /// radio through it.
    pub ignores_scan_lists: bool,
    /// What the program is called in messages.
    pub program: &'static str,
    /// Whether squelch level 0 means "open" (the qdmr manual) or "the radio's own setting"
    /// (RadioFoundry, which reads it like `!default`).
    pub squelch_zero_is_open: bool,
    /// Whether the program has `am:` channels (qdmr 0.14 and later).
    pub am_channels: bool,
    /// The channel key that names its scan list: qdmr's manual says `scanList`, its exports
    /// since 0.11 write `scanListRef`. Both are read.
    pub scan_list_key: &'static str,
    /// Whether every channel and contact gets an `openGD77` block (as RadioFoundry writes), or
    /// only those that have something in it (non-default kept keys, scan skip flags set).
    pub always_opengd77_block: bool,
    /// How channel timeouts are written.
    pub timeouts: TimeoutStyle,
    /// The highest frequency the program can store, if it has a limit for every radio.
    pub max_frequency: Option<Frequency>,
    /// How sure [`detect`] is about each kind of file.
    pub detect: DetectRanks,
}

/// How a program stores the transmit timeout of a channel.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TimeoutStyle {
    /// RadioFoundry: steps of 15 s from 15 s to 3825 s, written with units (`3 min`), no "off".
    Steps15,
    /// qdmr: any number of seconds, written bare; 0 turns the timeout off.
    Seconds,
}

/// How a dialect rates a file for [`detect`]. Both programs open each other's files, so the
/// rating depends on which program the file looks like it came from.
pub struct DetectRanks {
    /// The file has a top-level `radioFoundry` block (only the RadioFoundry editor writes it).
    pub marked: Detection,
    /// The file has `version` and `channels` but no `radioFoundry` block.
    pub versioned: Detection,
    /// The file has `channels` and `radioIDs` or `contacts`, but no `version`.
    pub loose: Detection,
}

/// The one file of a package. qdmr lets you name it anything; this is what plungle writes.
pub const OUTPUT_FILE: &str = "codeplug.yaml";
/// The qdmr version plungle writes (what RadioFoundry's editor writes too).
const VERSION: &str = "0.15.1";

/// The RadioFoundry Codeplug Editor's use of the format. Limits are RadioFoundry's open-firmware
/// codeplug record limits (the spec's section 3 and the editor's own table).
pub static RADIOFOUNDRY: Dialect = Dialect {
    info: DriverInfo {
        id: "radiofoundry",
        name: "RadioFoundry Codeplug Editor (qdmr YAML)",
        radios: &[
            "Baofeng DM-32UV",
            "Baofeng DM-1701 / Retevis RT84",
            "Baofeng DM-1801 / DM-1801 Pro",
            "Radioddity DB25-D PRO / Kydera CDR-300UV",
            "TYT MD-380 / MD-390 / Retevis RT3",
            "TYT MD-UV380 / MD-UV390 / MD-UV390 Plus 10 W",
            "Retevis RT3S",
            "TYT MD-9600 / Retevis RT90",
            "Retevis RT10",
        ],
        cps: "RadioFoundry Codeplug Editor (qdmr YAML 0.15)",
        can_parse: true,
        can_generate: true,
        limits: Limits {
            modes: &[ModeKind::Fm, ModeKind::Dmr],
            // The ranges differ per radio (most cover 136-174 and 400-480 MHz, the RT10 is
            // 902-928 MHz), so none are declared: the bandplan check warns about frequencies
            // outside its bands, and the writer about what the editor cannot store at all.
            frequency_ranges: &[],
            channels: Some(1024),
            channel_name_len: Some(16),
            zones: Some(68),
            zone_name_len: Some(16),
            channels_per_zone: Some(80),
            // Scan lists are written but the editor ignores them (see `ignores_scan_lists`).
            scan_lists: None,
            scan_list_name_len: None,
            channels_per_scan_list: None,
            talkgroups: Some(1024),
            talkgroup_name_len: Some(16),
            talkgroup_lists: Some(76),
            talkgroup_list_name_len: Some(16),
            talkgroups_per_list: Some(32),
            radio_ids: None,
            radio_id_name_len: Some(8),
        },
        default_encoding: TextEncoding::UTF_8,
        files: &[OUTPUT_FILE],
        export_instructions: "1. Open the RadioFoundry Codeplug Editor (https://radiofoundry.org/codeplug/).\n\
            2. Read the codeplug from the radio, or open a file.\n\
            3. Save the codeplug as a **qdmr YAML** file (`.yaml`) and give plungle that file.",
        import_instructions: "1. In the RadioFoundry Codeplug Editor choose **Open File** and select the generated `codeplug.yaml`. \
            This replaces the channels, zones, contacts and group lists of the open codeplug.\n\
            2. Check the result, then write the codeplug to the radio.",
    },
    ignores_admit: true,
    ignores_scan_lists: true,
    program: "the RadioFoundry Codeplug Editor",
    squelch_zero_is_open: false,
    am_channels: false,
    scan_list_key: "scanList",
    always_opengd77_block: true,
    timeouts: TimeoutStyle::Steps15,
    // The channel record holds 8 BCD digits of 10 Hz, and the editor refuses 1 GHz or more
    // (`validate` in its model.js, build 99a4c0ca).
    max_frequency: Some(Frequency::from_hz(999_999_990)),
    detect: DetectRanks {
        marked: Detection::Certain,
        versioned: Detection::Likely,
        loose: Detection::Likely,
    },
};

/// Plain qdmr (`dmrconf`). qdmr checks limits per radio model when it verifies or encodes a
/// codeplug and its manual lists none, so nothing is limited, truncated or dropped here, and no
/// frequency range is declared (an empty list means "unknown", not "nothing allowed").
pub static QDMR: Dialect = Dialect {
    info: DriverInfo {
        id: "qdmr",
        name: "qdmr YAML codeplug",
        // From qdmr's README; qdmr supports more, and each has its own limits.
        radios: &[
            "OpenGD77 / OpenRD5R",
            "OpenUV390",
            "Radioddity GD-77 / GD-73",
            "Baofeng / Radioddity RD-5R",
            "TYT MD-390 / Retevis RT8",
            "TYT MD-UV380",
            "TYT MD-UV390 / Retevis RT3S",
            "TYT MD-2017 / Retevis RT82",
            "AnyTone AT-D878UV / AT-D868UVE / AT-D578UV / AT-D168UV",
            "BTECH DM-1701 / Retevis RT84",
            "Baofeng BF-1801A6 / DM-32UV",
            "and others, see https://dm3mat.darc.de/qdmr/#dev",
        ],
        cps: "qdmr 0.15 / dmrconf (extensible YAML codeplug)",
        can_parse: true,
        can_generate: true,
        limits: Limits {
            modes: &[ModeKind::Fm, ModeKind::Dmr, ModeKind::Am],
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
        default_encoding: TextEncoding::UTF_8,
        files: &[OUTPUT_FILE],
        export_instructions: "1. Open qdmr and read the codeplug from the radio, or open a file.\n\
            2. Choose **Save codeplug** and save it as a YAML file (`.yaml`); or run `dmrconf --radio <model> read codeplug.yaml`.\n\
            3. Give plungle that file.",
        import_instructions: "1. In qdmr choose **Open codeplug** and select the generated `codeplug.yaml`; or use it with `dmrconf`.\n\
            2. Check the codeplug (qdmr verifies it against your radio's limits), then write it to the radio from qdmr (`dmrconf write`).",
    },
    ignores_admit: false,
    ignores_scan_lists: false,
    program: "qdmr",
    squelch_zero_is_open: true,
    am_channels: true,
    scan_list_key: "scanListRef",
    always_opengd77_block: false,
    timeouts: TimeoutStyle::Seconds,
    max_frequency: None,
    detect: DetectRanks {
        marked: Detection::Likely,
        versioned: Detection::Certain,
        loose: Detection::Likely,
    },
};

/// Driver for the RadioFoundry Codeplug Editor's qdmr YAML files.
pub struct RadioFoundry;

/// Driver for plain qdmr's YAML files.
pub struct Qdmr;

// The two drivers differ only in their dialect, so both forward to the same functions.
impl Driver for RadioFoundry {
    fn info(&self) -> &DriverInfo {
        &RADIOFOUNDRY.info
    }

    fn detect(&self, files: &FileSet) -> Detection {
        detect(&RADIOFOUNDRY, files)
    }

    fn parse(
        &self,
        files: &FileSet,
        options: &ParseOptions,
        diags: &mut Diagnostics,
    ) -> Result<Codeplug, Fatal> {
        read::parse(&RADIOFOUNDRY, files, options, diags)
    }

    fn generate(
        &self,
        codeplug: &Codeplug,
        _options: &GenerateOptions,
        diags: &mut Diagnostics,
    ) -> Result<FileSet, Fatal> {
        Ok(write::generate(&RADIOFOUNDRY, codeplug, diags))
    }
}

impl Driver for Qdmr {
    fn info(&self) -> &DriverInfo {
        &QDMR.info
    }

    fn detect(&self, files: &FileSet) -> Detection {
        detect(&QDMR, files)
    }

    fn parse(
        &self,
        files: &FileSet,
        options: &ParseOptions,
        diags: &mut Diagnostics,
    ) -> Result<Codeplug, Fatal> {
        read::parse(&QDMR, files, options, diags)
    }

    fn generate(
        &self,
        codeplug: &Codeplug,
        _options: &GenerateOptions,
        diags: &mut Diagnostics,
    ) -> Result<FileSet, Fatal> {
        Ok(write::generate(&QDMR, codeplug, diags))
    }
}

/// YAML files of a package, shortest path first.
fn yaml_files(files: &FileSet) -> Vec<&File> {
    let mut found: Vec<&File> = files
        .iter()
        .filter(|f| {
            let name = f.name().to_lowercase();
            name.ends_with(".yaml") || name.ends_with(".yml")
        })
        .collect();
    found.sort_by(|a, b| (a.path.len(), &a.path).cmp(&(b.path.len(), &b.path)));
    found
}

/// How much `file` looks like a qdmr codeplug, from its top-level keys alone (no full parse, so
/// detecting is cheap even for a big file). `d` says how sure each kind of file makes it.
fn detect_file(d: &Dialect, file: &File) -> Detection {
    if file.bytes.len() > yaml::MAX_BYTES {
        return Detection::No;
    }
    let mut scratch = Diagnostics::new();
    let Ok(decoded) = text::decode(
        &file.path,
        &file.bytes,
        TextEncoding::UTF_8,
        None,
        &mut scratch,
    ) else {
        return Detection::No;
    };
    let has = |key: &str| {
        decoded.text.lines().any(|l| {
            l.strip_prefix(key)
                .is_some_and(|rest| rest.trim_start().starts_with(':'))
        })
    };
    if has("radioFoundry") {
        d.detect.marked
    } else if has("version") && has("channels") {
        d.detect.versioned
    } else if has("channels") && (has("radioIDs") || has("contacts")) {
        d.detect.loose
    } else {
        Detection::No
    }
}

fn detect(d: &Dialect, files: &FileSet) -> Detection {
    yaml_files(files)
        .into_iter()
        .map(|f| detect_file(d, f))
        .max()
        .unwrap_or(Detection::No)
}
