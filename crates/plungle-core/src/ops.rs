//! High-level operations shared by the CLI and the web front-end.
//!
//! Each operation returns an [`Outcome`]: its result (if it got far enough) plus every
//! diagnostic. Front-ends only gather input bytes, call these, and present the outcome.

use serde::Serialize;

use crate::archive::{self, ZipLimits};
use crate::bandplan::Bandplan;
use crate::diagnostics::{Code, Diagnostic, Diagnostics, Fatal, Outcome};
use crate::drivers::{self, Detection, Driver, GenerateOptions, ParseOptions};
use crate::json;
use crate::model::{Codeplug, Counts};
use crate::package::FileSet;
use crate::text::TextEncoding;
use crate::validate;

/// Id used for plungle's own JSON format where a driver id is expected.
pub const PLUNGLE_JSON: &str = "plungle_json";

/// Builds a package from uploaded files. Zips are unpacked in place (their files join the
/// others; same-named files are reported as duplicates). A single common top-level folder is
/// stripped.
pub fn load_files(files: Vec<(String, Vec<u8>)>) -> Outcome<FileSet> {
    let mut diags = Diagnostics::new();
    let result = load_files_inner(files, &mut diags);
    Outcome::from_result(result, diags)
}

fn load_files_inner(
    files: Vec<(String, Vec<u8>)>,
    diags: &mut Diagnostics,
) -> Result<FileSet, Fatal> {
    if files.is_empty() {
        return Err(Diagnostic::new(Code::EmptyInput, "no files were provided")
            .help("Choose the folder (or zip) your CPS exported, or a plungle .json file.")
            .into());
    }
    let mut set = FileSet::new();
    for (path, bytes) in files {
        let is_zip = path.to_lowercase().ends_with(".zip") || archive::looks_like_zip(&bytes);
        if is_zip {
            let inner = archive::read_zip(&path, &bytes, ZipLimits::default(), diags)?;
            for f in inner.iter() {
                set.insert(&f.path, f.bytes.clone(), diags);
            }
        } else {
            set.insert(&path, bytes, diags);
        }
    }
    set.strip_common_prefix();
    if set.is_empty() {
        return Err(Diagnostic::new(Code::EmptyInput, "the input contains no files").into());
    }
    Ok(set)
}

/// One driver's detection result.
#[derive(Debug, Clone, Serialize)]
pub struct DetectionResult {
    pub driver: &'static str,
    pub name: &'static str,
    pub detection: Detection,
}

/// Ranks the formats `files` might be in, most likely first (only `Possible` or better).
/// plungle JSON is reported as [`PLUNGLE_JSON`].
pub fn detect(files: &FileSet) -> Vec<DetectionResult> {
    let mut results: Vec<DetectionResult> = Vec::new();
    if find_plungle_json(files).is_some() {
        results.push(DetectionResult {
            driver: PLUNGLE_JSON,
            name: "plungle JSON",
            detection: Detection::Certain,
        });
    }
    for d in drivers::all() {
        let detection = d.detect(files);
        if detection >= Detection::Possible {
            results.push(DetectionResult {
                driver: d.info().id,
                name: d.info().name,
                detection,
            });
        }
    }
    results.sort_by_key(|r| std::cmp::Reverse(r.detection));
    results
}

/// The package's plungle JSON file, if exactly one file is one (other files, such as a stray
/// README or .DS_Store, are ignored).
fn find_plungle_json(files: &FileSet) -> Option<&crate::package::File> {
    let mut found = files.iter().filter(|f| {
        f.path.to_lowercase().ends_with(".json") && json::looks_like_plungle_json(&f.bytes)
    });
    match (found.next(), found.next()) {
        (Some(file), None) => Some(file),
        _ => None,
    }
}

/// Options for [`import`].
#[derive(Debug, Clone, Default)]
pub struct ImportOptions {
    /// Driver id, [`PLUNGLE_JSON`], or `None` to auto-detect.
    pub format: Option<String>,
    /// Force this encoding for all text files.
    pub encoding: Option<TextEncoding>,
}

/// Result of [`import`].
#[derive(Debug, Clone, Serialize)]
pub struct Imported {
    pub codeplug: Codeplug,
    /// The format that was read (driver id or [`PLUNGLE_JSON`]).
    pub format: String,
    pub counts: Counts,
}

/// Reads a codeplug from a package (CPS export or plungle JSON) and validates it against the
/// bandplan.
pub fn import(files: &FileSet, options: &ImportOptions, bandplan: &Bandplan) -> Outcome<Imported> {
    let mut diags = Diagnostics::new();
    let result = import_inner(files, options, bandplan, &mut diags);
    Outcome::from_result(result, diags)
}

fn import_inner(
    files: &FileSet,
    options: &ImportOptions,
    bandplan: &Bandplan,
    diags: &mut Diagnostics,
) -> Result<Imported, Fatal> {
    let format = match &options.format {
        Some(f) => f.clone(),
        None => match detect(files).first() {
            Some(best) => best.driver.to_string(),
            None => {
                return Err(Diagnostic::new(
                    Code::WrongFormat,
                    "could not recognize the format of these files",
                )
                .help(format!(
                    "Choose the format explicitly. Supported: {}.",
                    format_list()
                ))
                .into());
            }
        },
    };
    let codeplug = if format == PLUNGLE_JSON {
        let file = find_plungle_json(files)
            .or_else(|| {
                files
                    .iter()
                    .find(|f| f.path.to_lowercase().ends_with(".json"))
            })
            .or_else(|| files.iter().next())
            .ok_or_else(|| Diagnostic::new(Code::EmptyInput, "no files were provided"))?;
        json::read(&file.path, &file.bytes, diags)?
    } else {
        let driver = find_driver(&format)?;
        if !driver.info().can_parse {
            return Err(Diagnostic::new(
                Code::WrongFormat,
                format!("{} can only be generated, not read", driver.info().name),
            )
            .into());
        }
        let parse_options = ParseOptions {
            encoding: options.encoding,
        };
        driver.parse(files, &parse_options, diags)?
    };
    diags.extend(validate::validate(&codeplug, bandplan, None));
    Ok(Imported {
        counts: codeplug.counts(),
        codeplug,
        format,
    })
}

/// What [`export`] produces.
#[derive(Debug, Clone)]
pub enum Output {
    /// One file (plungle JSON, or a single-file CPS format).
    File { name: String, bytes: Vec<u8> },
    /// Several files; front-ends offer these as one zip (see [`zip_output`]).
    Package(FileSet),
}

/// Writes a codeplug for `target` (driver id or [`PLUNGLE_JSON`]). The driver reports every value
/// it changes or leaves out to fit the target (REQUIREMENTS R-DIAG-03), so the conversion report
/// comes from the driver alone: the generic and bandplan checks already ran on import, and the
/// target-limit predictions of [`validate::validate_target`] would only repeat what the driver
/// reports (use [`validate`] for a pre-check). Front-ends must confirm before saving output that
/// has errors.
pub fn export(codeplug: &Codeplug, target: &str) -> Outcome<Output> {
    let mut diags = Diagnostics::new();
    let result = export_inner(codeplug, target, &mut diags);
    Outcome::from_result(result, diags)
}

fn export_inner(
    codeplug: &Codeplug,
    target: &str,
    diags: &mut Diagnostics,
) -> Result<Output, Fatal> {
    if target == PLUNGLE_JSON {
        return Ok(Output::File {
            name: "codeplug.json".to_string(),
            bytes: json::write(codeplug)?,
        });
    }
    let driver = find_driver(target)?;
    let info = driver.info();
    if !info.can_generate {
        return Err(Diagnostic::new(
            Code::WrongFormat,
            format!("{} can only be read, not generated", info.name),
        )
        .into());
    }
    let files = driver.generate(codeplug, &GenerateOptions::default(), diags)?;
    if files.len() == 1
        && let Some(f) = files.iter().next()
    {
        return Ok(Output::File {
            name: f.path.clone(),
            bytes: f.bytes.clone(),
        });
    }
    Ok(Output::Package(files))
}

/// Zips a multi-file package for download, adding a README.txt with the target CPS's import
/// instructions (REQUIREMENTS R-PKG-03).
pub fn zip_output(files: &FileSet, target: &str) -> Result<Vec<u8>, Fatal> {
    let mut files = files.clone();
    if let Some(driver) = drivers::find(target) {
        let info = driver.info();
        let readme = format!(
            "Generated by plungle {} for {} ({}).\r\n\r\nHow to import:\r\n{}\r\n\r\nVerify the codeplug in the CPS before writing it to a radio, and make sure you only transmit where your license allows.\r\n",
            crate::VERSION,
            info.name,
            info.cps,
            info.import_instructions.replace('\n', "\r\n"),
        );
        files.put("README.txt", readme.into_bytes());
    }
    archive::write_zip(&files)
}

/// Validates a codeplug (generic and bandplan checks), plus a target driver's limits if given.
pub fn validate(codeplug: &Codeplug, target: Option<&str>, bandplan: &Bandplan) -> Outcome<()> {
    let mut diags = validate::validate(codeplug, bandplan, None);
    let result = match target {
        None => Ok(()),
        Some(t) if t == PLUNGLE_JSON => Ok(()),
        Some(t) => find_driver(t).map(|d| {
            let info = d.info();
            diags.extend(validate::validate_target(codeplug, &info.limits, info.name));
        }),
    };
    Outcome::from_result(result, diags)
}

fn find_driver(id: &str) -> Result<&'static dyn Driver, Fatal> {
    drivers::find(id).ok_or_else(|| {
        Diagnostic::new(Code::WrongFormat, format!("unknown format \"{id}\""))
            .help(format!("Supported formats: {}.", format_list()))
            .into()
    })
}

fn format_list() -> String {
    let mut ids: Vec<&str> = vec![PLUNGLE_JSON];
    ids.extend(drivers::all().iter().map(|d| d.info().id));
    ids.join(", ")
}
