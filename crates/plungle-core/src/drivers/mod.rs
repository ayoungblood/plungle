//! Drivers: one per CPS export/import format.
//!
//! A driver converts between a CPS package ([`FileSet`]) and the shared [`Codeplug`] model. It
//! never touches the file system and reports every problem as a diagnostic. To add a driver,
//! implement [`Driver`] in a new module and add it to [`all`].

pub mod ailunce_hd1;
pub mod anytone;
pub mod chirp;
pub mod csv_util;
pub mod mototrbo;
pub mod opengd77;
pub mod qdmr;

use serde::Serialize;

use crate::diagnostics::{Diagnostics, Fatal};
use crate::model::{Codeplug, ModeKind};
use crate::package::FileSet;
use crate::text::TextEncoding;
use crate::values::Frequency;

/// What a driver can store, used to validate a codeplug before generating for it.
/// `None` means "no limit" or "unknown".
#[derive(Debug, Clone, Default, Serialize)]
pub struct Limits {
    pub modes: &'static [ModeKind],
    /// Inclusive frequency ranges the radio can transmit/receive on.
    pub frequency_ranges: &'static [(Frequency, Frequency)],
    pub channels: Option<usize>,
    pub channel_name_len: Option<usize>,
    pub zones: Option<usize>,
    pub zone_name_len: Option<usize>,
    pub channels_per_zone: Option<usize>,
    pub scan_lists: Option<usize>,
    pub scan_list_name_len: Option<usize>,
    pub channels_per_scan_list: Option<usize>,
    pub talkgroups: Option<usize>,
    pub talkgroup_name_len: Option<usize>,
    pub talkgroup_lists: Option<usize>,
    pub talkgroup_list_name_len: Option<usize>,
    pub talkgroups_per_list: Option<usize>,
    pub radio_ids: Option<usize>,
    pub radio_id_name_len: Option<usize>,
}

/// Static description of a driver, shown in both front-ends.
#[derive(Debug, Clone, Serialize)]
pub struct DriverInfo {
    /// Stable identifier used on the command line and in plungle JSON, e.g. "opengd77_rt3s".
    pub id: &'static str,
    /// Display name, e.g. "OpenGD77 CPS".
    pub name: &'static str,
    /// Radios known to work.
    pub radios: &'static [&'static str],
    /// The CPS (and version) the driver was written against.
    pub cps: &'static str,
    pub can_parse: bool,
    pub can_generate: bool,
    pub limits: Limits,
    /// Encoding assumed for input files without BOM that aren't valid UTF-8.
    #[serde(skip)]
    pub default_encoding: TextEncoding,
    /// Files a complete export contains (for messages and detection).
    pub files: &'static [&'static str],
    /// How to export from the CPS (Markdown, a few short steps).
    pub export_instructions: &'static str,
    /// How to import into the CPS (Markdown, a few short steps).
    pub import_instructions: &'static str,
}

/// How confident a driver is that a package is in its format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Detection {
    No,
    Possible,
    Likely,
    Certain,
}

/// Options for reading a CPS package.
#[derive(Debug, Clone, Default)]
pub struct ParseOptions {
    /// Use this encoding for every text file instead of detecting it.
    pub encoding: Option<TextEncoding>,
}

/// Options for writing a CPS package.
#[derive(Debug, Clone, Default)]
pub struct GenerateOptions {}

pub trait Driver: Sync {
    fn info(&self) -> &DriverInfo;

    /// How likely `files` is an export from this driver's CPS (file names, header rows).
    fn detect(&self, files: &FileSet) -> Detection;

    /// Reads a CPS export. Problems with individual values or records are pushed to `diags` and
    /// reading continues; only a package that can't be read at all returns `Err`.
    fn parse(
        &self,
        files: &FileSet,
        options: &ParseOptions,
        diags: &mut Diagnostics,
    ) -> Result<Codeplug, Fatal>;

    /// Writes a CPS import package. Every value changed or dropped to fit the target is reported.
    /// Callers validate against [`DriverInfo::limits`] first.
    fn generate(
        &self,
        codeplug: &Codeplug,
        options: &GenerateOptions,
        diags: &mut Diagnostics,
    ) -> Result<FileSet, Fatal>;
}

/// Every driver, in display order. (A `static`, because the `.rdt` drivers are statics.)
static ALL: [&dyn Driver; 12] = [
    &opengd77::OpenGd77,
    &anytone::AnytoneX78,
    &anytone::rdt::D878UV,
    &anytone::rdt::D878UVII,
    &anytone::rdt::D578UV,
    &anytone::rdt::D868UV,
    &anytone::rdt::D168UV,
    &chirp::Chirp,
    &qdmr::RadioFoundry,
    &qdmr::Qdmr,
    &ailunce_hd1::AilunceHd1,
    &mototrbo::MototrboCps16,
];

/// Every driver, in display order.
pub fn all() -> &'static [&'static dyn Driver] {
    &ALL
}

/// Looks a driver up by id.
pub fn find(id: &str) -> Option<&'static dyn Driver> {
    all().iter().copied().find(|d| d.info().id == id)
}
