//! Drivers for the Anytone CPS's own codeplug files (`.rdt`), one per radio model.
//!
//! The CPS saves a codeplug as one binary file. Unlike the CSV export (`anytone_x78`), the file
//! holds everything: radio settings, APRS, roaming, hotkeys, ... plungle reads and writes the
//! parts its model has (channels, radio IDs, zones, scan lists, talkgroups, RX group lists) and
//! keeps every other byte as it was. The layout was worked out from the fixtures alone; it is
//! documented with its evidence in `docs/radios/anytone_rdt.md`, which is worth reading first.
//!
//! The layout changes with each CPS release (the "revision", e.g. `V1299`), so a driver accepts
//! only the revision its fixture has and rejects others with an explanation (REQUIREMENTS
//! R-DRV-08). The modules:
//!
//! * [`bytes`]: reading and writing numbers, names and packed text without panicking.
//! * [`layout`]: the file as a list of records (where things are).
//! * [`read`] and [`write`]: records to the shared model and back (what things mean). Value
//!   spellings and rules shared with the CSV driver come from [`super::vocab`].
//!
//! Output written from another format starts from a template: the driver's fixture with its
//! channels, zones, lists and talkgroups removed. Its settings (welcome text, APRS, ...) are those
//! of the sample codeplug, which the user is told to review.

mod bytes;
mod layout;
mod read;
mod write;

use layout::{Layout, ZoneHide};

use super::{FREQUENCY_RANGES, MAX_NAME};
use crate::diagnostics::{Code, Diagnostic, Diagnostics, Fatal};
use crate::drivers::{Detection, Driver, DriverInfo, GenerateOptions, Limits, ParseOptions};
use crate::model::{Codeplug, ModeKind};
use crate::package::{File, FileSet};
use crate::text::TextEncoding;

/// The driver for one radio model and the file revision it reads and writes.
pub struct Model {
    info: DriverInfo,
    /// The revision string at the start and end of the file.
    tag: &'static [u8; layout::TAG_LEN],
    /// The model name stored at offset 9 (up to 8 bytes, NUL-padded).
    model_name: &'static str,
    layout: Layout,
    /// A file of this model and revision saved by the CPS, used as the starting point for
    /// output that does not come from such a file.
    template: &'static [u8],
    /// Shown when writing: the power levels' wattages are only known for the D878UV.
    power_note: Option<&'static str>,
}

// Limits: as for the CSV export (anytone_x78), since the radios are the same; counts the file
// stores in one byte cannot be larger than 255 anyway.
const LIMITS: Limits = Limits {
    modes: &[ModeKind::Fm, ModeKind::Dmr],
    frequency_ranges: &FREQUENCY_RANGES,
    channels: Some(super::MAX_CHANNELS),
    channel_name_len: Some(MAX_NAME),
    zones: Some(super::MAX_ZONES),
    zone_name_len: Some(MAX_NAME),
    channels_per_zone: Some(super::MAX_CHANNELS_PER_ZONE),
    scan_lists: Some(super::MAX_SCAN_LISTS),
    scan_list_name_len: Some(MAX_NAME),
    channels_per_scan_list: Some(super::MAX_CHANNELS_PER_SCAN_LIST),
    talkgroups: Some(super::MAX_TALKGROUPS),
    talkgroup_name_len: Some(MAX_NAME),
    talkgroup_lists: Some(super::MAX_RX_GROUPS),
    talkgroup_list_name_len: Some(MAX_NAME),
    talkgroups_per_list: Some(super::MAX_TALKGROUPS_PER_RX_GROUP),
    radio_ids: Some(super::MAX_RADIO_IDS),
    radio_id_name_len: Some(MAX_NAME),
};

const EXPORT_INSTRUCTIONS: &str = "1. Open your codeplug in the Anytone CPS.\n\
    2. Choose **File > Save As** and save it as an `.rdt` file.\n\
    3. Give plungle that file.";

const IMPORT_INSTRUCTIONS: &str = "1. In the Anytone CPS choose **File > Open** and open the generated `.rdt` file.\n\
    2. Check the channels, and the radio settings (Optional Setting, APRS, ...): when the source was not an `.rdt` \
    file of the same radio, they come from plungle's sample codeplug.\n\
    3. Save it, then write it to the radio. plungle's `.rdt` output has not yet been tested in the CPS.";

macro_rules! fixture {
    ($path:literal) => {
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/anytone_d878uv/",
            $path
        ))
    };
}

// The layouts per revision (docs/radios/anytone_rdt.md, "Revisions").
pub static D878UV: Model = Model {
    info: DriverInfo {
        id: "anytone_d878uv_rdt",
        name: "Anytone D878UV CPS file (.rdt)",
        radios: &["Anytone AT-D878UV"],
        cps: "Anytone D878UV CPS 3.04 (file revision V1299)",
        can_parse: true,
        can_generate: true,
        limits: LIMITS,
        default_encoding: TextEncoding::WINDOWS_1252,
        files: &["<codeplug>.rdt"],
        export_instructions: EXPORT_INSTRUCTIONS,
        import_instructions: IMPORT_INSTRUCTIONS,
    },
    tag: b"V1299",
    model_name: "D878UV",
    layout: Layout {
        channel_tail: 27,
        zone_hide: ZoneHide::AfterList,
        scan_settings: 11,
        mid_len: 16,
        scan_flag_is_zone: false,
        simplex_offset_is_rx: false,
    },
    template: fixture!("basic.rdt"),
    power_note: None,
};

pub static D878UVII: Model = Model {
    info: DriverInfo {
        id: "anytone_d878uvii_rdt",
        name: "Anytone D878UVII CPS file (.rdt)",
        radios: &["Anytone AT-D878UVII"],
        cps: "Anytone D878UV CPS (file revision V1300)",
        can_parse: true,
        can_generate: true,
        limits: LIMITS,
        default_encoding: TextEncoding::WINDOWS_1252,
        files: &["<codeplug>.rdt"],
        export_instructions: EXPORT_INSTRUCTIONS,
        import_instructions: IMPORT_INSTRUCTIONS,
    },
    tag: b"V1300",
    model_name: "D878UVII",
    layout: Layout {
        channel_tail: 27,
        zone_hide: ZoneHide::AfterList,
        scan_settings: 11,
        mid_len: 17,
        scan_flag_is_zone: false,
        simplex_offset_is_rx: true,
    },
    template: fixture!("rmham_anytone_2024-11-27/RMHAM_Anytone_878_Sample_2024-11-27.rdt"),
    power_note: None,
};

pub static D578UV: Model = Model {
    info: DriverInfo {
        id: "anytone_d578uv_rdt",
        name: "Anytone D578UV CPS file (.rdt)",
        radios: &["Anytone AT-D578UV (power levels unverified)"],
        cps: "Anytone D578UV CPS (file revision V1053)",
        can_parse: true,
        can_generate: true,
        limits: LIMITS,
        default_encoding: TextEncoding::WINDOWS_1252,
        files: &["<codeplug>.rdt"],
        export_instructions: EXPORT_INSTRUCTIONS,
        import_instructions: IMPORT_INSTRUCTIONS,
    },
    tag: b"V1053",
    model_name: "D578UV",
    layout: Layout {
        channel_tail: 32,
        zone_hide: ZoneHide::AfterList,
        scan_settings: 14,
        mid_len: 17,
        scan_flag_is_zone: false,
        simplex_offset_is_rx: true,
    },
    template: fixture!("rmham_anytone_2024-11-27/RMHAM_Anytone_578_Sample_2024-11-27.rdt"),
    power_note: Some(
        "The D578UV is a mobile radio; power levels were chosen using the handheld D878UV's wattages (Low 1 W, Mid 2.5 W, High 5 W, Turbo 7 W), so the radio transmits with more power than those numbers",
    ),
};

pub static D868UV: Model = Model {
    info: DriverInfo {
        id: "anytone_d868uv_rdt",
        name: "Anytone D868UV CPS file (.rdt)",
        radios: &["Anytone AT-D868UVE (power levels unverified)"],
        cps: "Anytone D868UV CPS (file revision V1244)",
        can_parse: true,
        can_generate: true,
        limits: LIMITS,
        default_encoding: TextEncoding::WINDOWS_1252,
        files: &["<codeplug>.rdt"],
        export_instructions: EXPORT_INSTRUCTIONS,
        import_instructions: IMPORT_INSTRUCTIONS,
    },
    tag: b"V1244",
    model_name: "D868UVE",
    layout: Layout {
        channel_tail: 6,
        zone_hide: ZoneHide::Absent,
        scan_settings: 11,
        mid_len: 16,
        scan_flag_is_zone: true,
        simplex_offset_is_rx: true,
    },
    template: fixture!("rmham_anytone_2024-11-27/RMHAM_Anytone_868_Sample_2024-11-27.rdt"),
    power_note: Some(
        "Power levels were chosen using the D878UV's wattages (Low 1 W, Mid 2.5 W, High 5 W, Turbo 7 W); the D868UV's own levels are not verified",
    ),
};

pub static D168UV: Model = Model {
    info: DriverInfo {
        id: "anytone_d168uv_rdt",
        name: "Anytone D168UV CPS file (.rdt)",
        radios: &["Anytone AT-D168UV (power levels unverified)"],
        cps: "Anytone D168UV CPS (file revision V1290)",
        can_parse: true,
        can_generate: true,
        limits: LIMITS,
        default_encoding: TextEncoding::WINDOWS_1252,
        files: &["<codeplug>.rdt"],
        export_instructions: EXPORT_INSTRUCTIONS,
        import_instructions: IMPORT_INSTRUCTIONS,
    },
    tag: b"V1290",
    model_name: "D168UV",
    layout: Layout {
        channel_tail: 33,
        zone_hide: ZoneHide::AfterName,
        scan_settings: 11,
        mid_len: 17,
        scan_flag_is_zone: false,
        simplex_offset_is_rx: true,
    },
    template: fixture!("rmham_anytone_2024-11-27/RMHAM_Anytone_168_Sample_2024-11-27.rdt"),
    power_note: Some(
        "Power levels were chosen using the D878UV's wattages (Low 1 W, Mid 2.5 W, High 5 W, Turbo 7 W); the D168UV's own levels are not verified",
    ),
};

/// Every model, for messages that list what is supported.
static MODELS: [&Model; 5] = [&D878UV, &D878UVII, &D578UV, &D868UV, &D168UV];

/// The revision string and model name a file starts with, if it looks like an `.rdt` file.
fn identify(bytes: &[u8]) -> Option<(String, String)> {
    let tag = bytes.get(..layout::TAG_LEN)?;
    let looks_like_tag = tag.first() == Some(&b'V') && tag.iter().skip(1).all(u8::is_ascii_digit);
    if !looks_like_tag {
        return None;
    }
    let model = bytes.get(9..17)?;
    let model: String = model
        .iter()
        .take_while(|&&b| b != 0)
        .map(|&b| char::from(b))
        .collect();
    Some((String::from_utf8_lossy(tag).into_owned(), model))
}

fn is_rdt_name(file: &File) -> bool {
    file.name().to_ascii_lowercase().ends_with(".rdt")
}

fn supported_list() -> String {
    MODELS
        .iter()
        .map(|m| {
            format!(
                "{} ({}, driver {})",
                m.model_name,
                String::from_utf8_lossy(m.tag),
                m.info.id
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

impl Model {
    fn matches(&self, bytes: &[u8]) -> bool {
        identify(bytes).is_some_and(|(tag, model)| {
            tag.as_bytes() == self.tag.as_slice() && model == self.model_name
        })
    }

    /// The input file: the one of this model and revision, else the only `.rdt` file.
    fn input<'a>(&self, files: &'a FileSet) -> Result<&'a File, Fatal> {
        if let Some(file) = files.iter().find(|f| self.matches(&f.bytes)) {
            return Ok(file);
        }
        let rdt: Vec<&File> = files
            .iter()
            .filter(|f| is_rdt_name(f) || identify(&f.bytes).is_some())
            .collect();
        let Some(file) = rdt.first() else {
            return Err(Diagnostic::new(
                Code::MissingFile,
                "No Anytone codeplug file (.rdt) was given",
            )
            .help("Save the codeplug in the Anytone CPS (File > Save As) and give plungle the .rdt file.")
            .into());
        };
        let found = match identify(&file.bytes) {
            Some((tag, model)) => format!("a {model} file of revision {tag}"),
            None => "not a file plungle recognizes as an Anytone codeplug".to_string(),
        };
        Err(Diagnostic::new(
            Code::WrongFormat,
            format!(
                "\"{}\" is {found}; this driver reads {} files of revision {} only",
                file.path,
                self.model_name,
                String::from_utf8_lossy(self.tag)
            ),
        )
        .file(file.path.clone())
        .help(format!(
            "plungle knows these files: {}. The layout changes with every CPS release, so other revisions are not read; export CSV files from the CPS (driver anytone_x78) instead.",
            supported_list()
        ))
        .into())
    }
}

impl Driver for Model {
    fn info(&self) -> &DriverInfo {
        &self.info
    }

    fn detect(&self, files: &FileSet) -> Detection {
        let model = self;
        if files.iter().any(|f| model.matches(&f.bytes)) {
            return Detection::Certain;
        }
        // The same radio from another CPS release: offered so the user sees why it fails.
        let same_radio = files
            .iter()
            .any(|f| identify(&f.bytes).is_some_and(|(_, name)| name == model.model_name));
        if same_radio {
            Detection::Possible
        } else {
            Detection::No
        }
    }

    fn parse(
        &self,
        files: &FileSet,
        _options: &ParseOptions,
        diags: &mut Diagnostics,
    ) -> Result<Codeplug, Fatal> {
        let model = self;
        let file = model.input(files)?;
        for other in files.iter().filter(|f| f.path != file.path) {
            diags.push(
                Diagnostic::new(
                    Code::UnusedFile,
                    format!(
                        "\"{}\" is not used; only \"{}\" is read",
                        other.path, file.path
                    ),
                )
                .file(other.path.clone()),
            );
        }
        read::read_file(model, file, diags)
    }

    fn generate(
        &self,
        codeplug: &Codeplug,
        _options: &GenerateOptions,
        diags: &mut Diagnostics,
    ) -> Result<FileSet, Fatal> {
        write::write_file(self, codeplug, diags)
    }
}

// --- extras: what plungle keeps that its model has no place for ----------------------------------

/// Codeplug-level keys (values are hex unless noted).
const KEY_FILE_NAME: &str = "file name"; // text
const KEY_SETTINGS: &str = "settings";
const KEY_SECTION_A: &str = "section A";
const KEY_MID: &str = "section G";
const KEY_REST: &str = "rest";
const KEY_VFO: &str = "VFO channels";
const KEY_TALKGROUP_END: &str = "talkgroup end";
/// Per-item keys.
const KEY_RECORD: &str = "record";
const KEY_SLOT: &str = "slot";
const KEY_ZONE_A: &str = "A channel";
const KEY_ZONE_B: &str = "B channel";
const KEY_HIDE: &str = "hide";
const KEY_SCAN_SETTINGS: &str = "settings";
const KEY_FLAGS: &str = "flags";

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    let text = text.trim();
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| {
            text.get(i..i + 2)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_template_is_its_own_model() {
        for model in MODELS {
            assert!(model.matches(model.template), "{}", model.info.id);
            let others = MODELS.iter().filter(|m| m.matches(model.template)).count();
            assert_eq!(others, 1);
        }
    }

    #[test]
    fn hex_round_trip() {
        assert_eq!(hex(&[0, 0xab, 0x10]), "00ab10");
        assert_eq!(unhex("00ab10"), Some(vec![0, 0xab, 0x10]));
        assert_eq!(unhex("0"), None);
        assert_eq!(unhex("zz"), None);
    }
}
