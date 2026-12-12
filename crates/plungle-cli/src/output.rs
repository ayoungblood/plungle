//! Writing results to disk: a file, a folder of files, or a zip.

use std::fs;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};

use plungle_core::ops::{self, Output};
use plungle_core::package::FileSet;

use crate::error::CliError;

/// Writes `bytes` to the file at `path`, creating missing parent folders.
pub fn write_file(path: &Path, bytes: &[u8]) -> Result<(), CliError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| CliError::io("create folder", parent, &e))?;
    }
    fs::write(path, bytes).map_err(|e| CliError::io("write", path, &e))
}

/// Writes data (plungle JSON) to stdout.
pub fn write_stdout(bytes: &[u8]) -> Result<(), CliError> {
    let mut stdout = io::stdout().lock();
    stdout
        .write_all(bytes)
        .and_then(|()| stdout.flush())
        .map_err(|e| CliError::new(format!("could not write to stdout: {e}")))
}

/// True if `path` ends in ".zip" (any case).
fn is_zip_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
}

/// Refuses to overwrite existing output unless `--force` was given: a file or zip that already
/// exists, or a folder that already has files in it. Called before the work starts (so the user
/// isn't kept waiting) and again before writing.
pub fn check_destination(dest: &Path, force: bool) -> Result<(), CliError> {
    if force || !dest.exists() {
        return Ok(());
    }
    if dest.is_dir() {
        let has_files = fs::read_dir(dest)
            .map(|mut entries| entries.next().is_some())
            .map_err(|e| CliError::io("read folder", dest, &e))?;
        if !has_files {
            return Ok(()); // an empty folder is fine to fill
        }
        return Err(
            CliError::new(format!("{} already has files in it", dest.display())).help(
                "Choose a new folder name or empty this one. To write into it anyway, add \
                 --force (files with the same names are replaced; other files are left alone).",
            ),
        );
    }
    Err(CliError::new(format!("{} already exists", dest.display()))
        .help("Choose a new file name, or add --force to replace it."))
}

/// Writes a generated package (the caller has already run [`check_destination`]): to a zip if `dest` ends in ".zip", else into the folder `dest`.
/// A single-file output goes to `dest` itself if `dest` has an extension (like `codeplug.json`),
/// otherwise into the folder `dest` under its own name. Returns a short description of where the
/// output went, for the summary line.
pub fn write_output(
    output: &Output,
    target: &str,
    dest: &Path,
    force: bool,
) -> Result<String, CliError> {
    check_destination(dest, force)?;
    if is_zip_path(dest) {
        let files = match output {
            Output::Package(files) => files.clone(),
            Output::File { name, bytes } => {
                let mut files = FileSet::new();
                files.put(name, bytes.clone());
                files
            }
        };
        let zip = ops::zip_output(&files, target)?;
        write_file(dest, &zip)?;
        return Ok(dest.display().to_string());
    }

    match output {
        Output::File { bytes, .. } if dest.extension().is_some() && !dest.is_dir() => {
            write_file(dest, bytes)?;
            Ok(dest.display().to_string())
        }
        Output::File { name, bytes } => {
            write_file(&safe_join(dest, name)?, bytes)?;
            Ok(folder_label(dest))
        }
        Output::Package(files) => {
            // Create the folder even if the package is empty, so the user sees where it went.
            fs::create_dir_all(dest).map_err(|e| CliError::io("create folder", dest, &e))?;
            for file in files.iter() {
                write_file(&safe_join(dest, &file.path)?, &file.bytes)?;
            }
            Ok(folder_label(dest))
        }
    }
}

/// "out" -> "out/" (and "out/" stays "out/").
fn folder_label(dest: &Path) -> String {
    format!("{}/", dest.display().to_string().trim_end_matches('/'))
}

/// `dest/relative`, refusing paths that could escape `dest` (absolute paths or "..").
/// Drivers never produce these, but file names should never be trusted blindly.
fn safe_join(dest: &Path, relative: &str) -> Result<PathBuf, CliError> {
    let is_safe = !relative.is_empty()
        && Path::new(relative)
            .components()
            .all(|c| matches!(c, Component::Normal(_)));
    if !is_safe {
        return Err(CliError::new(format!(
            "refusing to write the unsafe file name \"{relative}\""
        )));
    }
    Ok(dest.join(relative))
}
