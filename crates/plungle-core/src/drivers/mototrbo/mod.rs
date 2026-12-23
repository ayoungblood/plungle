//! Driver for MOTOTRBO CPS 16 codeplugs (`mototrbo_cps16`): the XML inside a `.ctb` file.
//!
//! MOTOTRBO CPS 16 (the last CPS before CPS 2.0) saves a codeplug as a `.ctb` file: an
//! `<ARCHIVE TYPE="GEMSTONE">` wrapper around an encrypted, compressed and signed XML document.
//! plungle does not decrypt or encrypt `.ctb` files: that needs a key taken from the CPS, and the
//! tools that do it live outside this repository on purpose (see `docs/radios/mototrbo_cps16.md`).
//! This driver reads and writes the decrypted XML, whose root is
//! `<LTD_CODEPLUG VERSION="14.00.13">`.
//!
//! Format notes (from `fixtures/motorola_xpr7550/basic.ctb.xml`, an XPR 7550 on R02.09.00; the
//! full reference is the driver doc page):
//!
//! * Every value is an element with an `Applicable` attribute (`Enabled`, `Disabled` = greyed
//!   out in the CPS, `NA` = not available on this radio) and a text value.
//! * Records carry a `ListID` (channels, lists) or `ListLetID` (list members). These are
//!   identifiers, not positions: they have gaps, and document order is the CPS display order.
//! * References are an element triple: `<X TypeID="T">n</X>`, `<XTYPE>T</XTYPE>` and `<XID>n</XID>`,
//!   where `T` is the kind of record referred to (`NONE` for no reference). The `Alias`
//!   attribute some of them carry is a stale display cache and is never read.
//! * Channels (`CNV_PER_CMP_TYPE`, about 250 elements each, in no fixed order), contacts
//!   (`DIGITAL_UCL_DLL_TYPE`), RX group lists (`RX_TG_LIST_DLT_TYPE`), scan lists
//!   (`SCAN_PER_DLT_TYPE`) and zones (`ZN_PER_ASGN_DLT_TYPE`) live in `APP_PARTITION`.
//! * A zone with `ZP_ZONETYPE` 0 is the "Channel Pool": channels that are in no zone.
//!
//! A codeplug holds thousands of settings plungle does not model. Reading keeps them: the
//! document without the records plungle models goes into the codeplug's extras, and each item
//! keeps how its record differs from the one plungle would write (`records.rs`). Writing puts
//! new records into that document, or into plungle's sample codeplug when there is none.

mod read;
mod records;
mod write;
mod xml;

use roxmltree::{Document, ParsingOptions};

use super::{Detection, Driver, DriverInfo, GenerateOptions, Limits, ParseOptions};
use crate::diagnostics::{Code, Diagnostic, Diagnostics, Fatal};
use crate::model::{Codeplug, ModeKind};
use crate::package::{File, FileSet};
use crate::text::{self, TextEncoding};
use crate::values::{Frequency, Power};

/// The driver's id, also the key of its entries in `extras`.
pub const DRIVER_ID: &str = "mototrbo_cps16";

/// `LTD_CODEPLUG VERSION`s read from real files. Others are read with a warning, and not written.
const VERIFIED_VERSIONS: [&str; 1] = ["14.00.13"];

/// The fixture (16 channels) is 0.9 MB; a full 1000-channel codeplug is estimated at 30 MB.
const MAX_BYTES: usize = 64 * 1024 * 1024;
/// About 12 nodes per line of the fixture; generous for 64 MB.
const MAX_NODES: u32 = 20_000_000;

/// Start of a decrypted codeplug, and of an encrypted CPS 16 `.ctb` file.
const XML_ROOT: &str = "<LTD_CODEPLUG";
const CTB_ROOT: &str = "<ARCHIVE TYPE=\"GEMSTONE\"";

/// The file plungle writes.
const OUTPUT_FILE: &str = "codeplug.ctb.xml";

// Record and list element names.
const APP_PARTITION: &str = "APP_PARTITION";
const CHANNEL: &str = "CNV_PER_CMP_TYPE";
const CHANNEL_GROUP: &str = "CNV_PER_CMP_TYPE_GRP";
const CONTACT_LIST: &str = "DIGITAL_UCL_DLT_TYPE";
const CONTACT: &str = "DIGITAL_UCL_DLL_TYPE";
const RADIO_CONFIG: &str = "RAD_CFG_CMP_TYPE";

/// Personality types (`CP_PERSTYPE`) plungle reads; others (Capacity Plus, trunking) are skipped.
const ANALOG: &str = "ANLGCONV";
const DIGITAL: &str = "DGTLCONV6PT25";

/// The XPR 7550(e)'s two power levels (XPR 7000e spec sheet): "High" depends on the band, "Low"
/// is 1 W on every band. Other MOTOTRBO radios differ (the SL7550e has 3 W, mobiles 25-45 W).
const LOW_POWER: Power = Power::watts(1);
/// (highest TX frequency of the band, high power in milliwatts), lowest band first.
const HIGH_POWER: [(Frequency, u32); 3] = [
    (Frequency::from_mhz(174), 5000),
    (Frequency::from_mhz(527), 4000),
    (Frequency::from_mhz(941), 2500),
];

/// The MOTOTRBO CPS 16 driver. Stateless; see [`INFO`] for what it declares.
pub struct MototrboCps16;

static INFO: DriverInfo = DriverInfo {
    id: DRIVER_ID,
    name: "MOTOTRBO CPS 16 (decrypted .ctb XML)",
    radios: &["Motorola XPR 7550", "Motorola XPR 7550e"],
    cps: "MOTOTRBO CPS 16.0 build 828, codeplug version 14.00.13 (firmware R02.09)",
    can_parse: true,
    can_generate: true,
    limits: Limits {
        modes: &[ModeKind::Fm, ModeKind::Dmr],
        // Per radio: the band is in the codeplug (`RS_BANDMINFREQ`), checked when writing.
        frequency_ranges: &[],
        channels: Some(1000),
        channel_name_len: Some(16),
        zones: Some(250),
        zone_name_len: Some(16),
        // Members per list: `ZP_LEQMAX`, `SP_LEQMAX`, `DU_LEQMAX` and `RXTG_LEQMAX` in the
        // fixture (the user guide says 16 per scan list; the file allows 15). Counts: user guide.
        // Name lengths of 16 are assumed (the radio alias is documented as 16).
        channels_per_zone: Some(160),
        scan_lists: Some(250),
        scan_list_name_len: Some(16),
        channels_per_scan_list: Some(15),
        talkgroups: Some(1000),
        talkgroup_name_len: Some(16),
        talkgroup_lists: None,
        talkgroup_list_name_len: Some(16),
        talkgroups_per_list: Some(16),
        radio_ids: Some(1),
        radio_id_name_len: Some(16),
    },
    default_encoding: TextEncoding::UTF_8,
    files: &["<name>.ctb.xml"],
    export_instructions: "1. Save the codeplug in MOTOTRBO CPS 16 (*File > Save*), which writes \
        an encrypted `.ctb` file.\n\
        2. Decrypt it with an external tool (see the driver page in plungle's docs), which \
        writes the XML document inside it.\n\
        3. Give plungle that XML file.",
    import_instructions: "1. Encrypt `codeplug.ctb.xml` into a `.ctb` file with the same external \
        tool used to decrypt it (see the driver page in plungle's docs).\n\
        2. Open the `.ctb` file in MOTOTRBO CPS 16 and check the channels, zones and radio \
        settings. When the source was not your radio's own codeplug, the radio settings come from \
        plungle's sample codeplug (an XPR 7550, UHF 403-512 MHz).\n\
        3. Write it to the radio from the CPS. plungle's output has not yet been tested in the CPS.",
};

impl Driver for MototrboCps16 {
    fn info(&self) -> &DriverInfo {
        &INFO
    }

    fn detect(&self, files: &FileSet) -> Detection {
        let mut best = Detection::No;
        for file in files.iter() {
            let found = match start_of(&file.bytes) {
                Start::Codeplug => Detection::Certain,
                // Not readable, but chosen so that parsing explains how to decrypt it.
                Start::Encrypted => Detection::Likely,
                Start::Other => Detection::No,
            };
            best = best.max(found);
        }
        best
    }

    fn parse(
        &self,
        files: &FileSet,
        options: &ParseOptions,
        diags: &mut Diagnostics,
    ) -> Result<Codeplug, Fatal> {
        let file = choose_file(files, diags)?;
        if file.bytes.len() > MAX_BYTES {
            return Err(Diagnostic::new(
                Code::WrongFormat,
                format!(
                    "{} is {} MB; plungle reads MOTOTRBO codeplugs up to {} MB",
                    file.path,
                    file.bytes.len() / (1024 * 1024),
                    MAX_BYTES / (1024 * 1024)
                ),
            )
            .file(&file.path)
            .into());
        }
        let decoded = text::decode(
            &file.path,
            &file.bytes,
            INFO.default_encoding,
            options.encoding,
            diags,
        )?;
        read::read(&decoded.text, &file.path, diags)
    }

    fn generate(
        &self,
        codeplug: &Codeplug,
        _options: &GenerateOptions,
        diags: &mut Diagnostics,
    ) -> Result<FileSet, Fatal> {
        write::generate(codeplug, diags)
    }
}

// =============================================================================================
// Choosing the file
// =============================================================================================

/// What a file starts with.
#[derive(PartialEq)]
enum Start {
    Codeplug,
    Encrypted,
    Other,
}

/// Looks at the start of a file, after a UTF-8 BOM, an XML declaration and white space.
fn start_of(bytes: &[u8]) -> Start {
    let head = bytes.get(..bytes.len().min(512)).unwrap_or_default();
    let head = String::from_utf8_lossy(head);
    let mut rest = head.trim_start_matches('\u{feff}').trim_start();
    if rest.starts_with("<?xml")
        && let Some(end) = rest.find("?>")
    {
        rest = rest.get(end + 2..).unwrap_or_default().trim_start();
    }
    if rest.starts_with(XML_ROOT) {
        Start::Codeplug
    } else if rest.starts_with(CTB_ROOT) {
        Start::Encrypted
    } else {
        Start::Other
    }
}

/// The decrypted codeplug with the shortest path; every other file is reported as unused.
fn choose_file<'a>(files: &'a FileSet, diags: &mut Diagnostics) -> Result<&'a File, Fatal> {
    let chosen = files
        .iter()
        .filter(|f| start_of(&f.bytes) == Start::Codeplug)
        .min_by_key(|f| (f.path.len(), f.path.clone()));
    let Some(chosen) = chosen else {
        if let Some(encrypted) = files
            .iter()
            .find(|f| start_of(&f.bytes) == Start::Encrypted)
        {
            return Err(Diagnostic::new(
                Code::WrongFormat,
                format!(
                    "{} is an encrypted MOTOTRBO CPS file; plungle reads the XML inside it",
                    encrypted.path
                ),
            )
            .file(&encrypted.path)
            .help(
                "Decrypt the .ctb file with an external tool first (see the mototrbo_cps16 \
                 driver page) and give plungle the XML it writes.",
            )
            .into());
        }
        return Err(Diagnostic::new(
            Code::MissingFile,
            "No decrypted MOTOTRBO codeplug (an XML file starting with <LTD_CODEPLUG>) was found",
        )
        .help("Give plungle the XML file decrypted from the CPS's .ctb file.")
        .into());
    };
    for file in files.iter().filter(|f| f.path != chosen.path) {
        diags.push(
            Diagnostic::new(
                Code::UnusedFile,
                format!(
                    "{} was not used; the codeplug is read from {}",
                    file.path, chosen.path
                ),
            )
            .file(&file.path),
        );
    }
    Ok(chosen)
}

// =============================================================================================
// Shared by reading and writing
// =============================================================================================

/// Parses a codeplug document. `xml` must be the output of [`replace_noncharacters`]; since that
/// keeps every byte position, node ranges also point into the original text.
fn parse_xml(xml: &str) -> Result<Document<'_>, roxmltree::Error> {
    let parsing = ParsingOptions {
        allow_dtd: false,
        nodes_limit: MAX_NODES,
        ..ParsingOptions::default()
    };
    Document::parse_with_options(xml, parsing)
}

/// Some CPS 16 codeplugs hold a character reference to U+FFFF (reported in `VA_RESERVED`), which
/// XML does not allow and the parser refuses. It is never in a value plungle reads, so it is
/// replaced with U+FFFD for parsing; the replacement has the same length, and writing copies
/// the original text.
fn replace_noncharacters(xml: &str) -> String {
    xml.replace("&#65535;", "&#65533;")
        .replace("&#xFFFF;", "&#xFFFD;")
        .replace("&#xffff;", "&#xfffd;")
}

/// The XPR 7550's high power for a transmit frequency (5 W VHF, 4 W UHF, 2.5 W 800/900 MHz).
fn high_power(tx: Frequency) -> Power {
    HIGH_POWER
        .iter()
        .find(|(top, _)| tx <= *top)
        .or(HIGH_POWER.last())
        .map_or(LOW_POWER, |(_, mw)| Power::Milliwatts(*mw))
}
