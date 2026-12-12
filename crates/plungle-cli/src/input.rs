//! Reading the input package from disk: a folder, a single file, or a .zip.
//!
//! The CLI only gathers bytes; `plungle_core::ops::load_files` builds the package (and unpacks
//! zips), so the CLI and the web page treat uploads identically.

use std::fs;
use std::io;
use std::path::Path;

use crate::error::CliError;

/// How deep to follow nested folders (protects against symlink loops).
const MAX_DEPTH: usize = 16;

/// Reads `path` into `(relative path with '/' separators, bytes)` pairs.
pub fn read_input(path: &Path) -> Result<Vec<(String, Vec<u8>)>, CliError> {
    let metadata = fs::metadata(path).map_err(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            CliError::new(format!("input not found: {}", path.display()))
                .help("Check the path. The input can be a folder, a single file, or a .zip.")
        } else {
            CliError::io("read", path, &e)
        }
    })?;

    let mut files = Vec::new();
    if metadata.is_dir() {
        walk(path, "", 0, &mut files)?;
    } else {
        // A file named on the command line is always read, even if its name starts with '.'.
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let bytes = fs::read(path).map_err(|e| CliError::io("read", path, &e))?;
        files.push((name, bytes));
    }
    log::info!("read {} file(s) from {}", files.len(), path.display());
    Ok(files)
}

/// Adds every file under `dir` (sorted by name, hidden files and folders skipped) to `out`.
/// `relative` is the path of `dir` below the input folder, or "" for the folder itself.
fn walk(
    dir: &Path,
    relative: &str,
    depth: usize,
    out: &mut Vec<(String, Vec<u8>)>,
) -> Result<(), CliError> {
    if depth > MAX_DEPTH {
        return Err(CliError::new(format!(
            "folders are nested too deeply under {} (is there a symbolic link loop?)",
            dir.display()
        )));
    }
    let mut entries = fs::read_dir(dir)
        .and_then(|entries| entries.collect::<Result<Vec<_>, _>>())
        .map_err(|e| CliError::io("read folder", dir, &e))?;
    // Directory order differs between systems; sort so results are reproducible.
    entries.sort_by_key(|entry| entry.file_name());

    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue; // hidden: .DS_Store, .git, editor files, ...
        }
        let path = entry.path();
        let relative_path = if relative.is_empty() {
            name
        } else {
            format!("{relative}/{name}")
        };
        if path.is_dir() {
            walk(&path, &relative_path, depth + 1, out)?;
        } else if path.is_file() {
            let bytes = fs::read(&path).map_err(|e| CliError::io("read", &path, &e))?;
            out.push((relative_path, bytes));
        }
        // Anything else (sockets, broken links) is ignored.
    }
    Ok(())
}
