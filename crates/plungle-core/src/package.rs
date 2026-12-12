//! In-memory file packages.
//!
//! A [`FileSet`] is what drivers read and write instead of touching the file system: the files a
//! CPS exported (or will import), as relative paths and bytes. Front-ends build one from uploaded
//! files, a folder, or a zip (see [`crate::archive`]), and write one out as files or a zip.

use std::collections::BTreeMap;

use crate::diagnostics::{Code, Diagnostic, Diagnostics};

/// One file in a package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    /// Relative path with '/' separators, as given (case preserved).
    pub path: String,
    pub bytes: Vec<u8>,
}

impl File {
    /// The last path component ("Export/Channel.CSV" → "Channel.CSV").
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }
}

/// A set of files keyed by normalized path. Lookups ignore case and path separators, because
/// CPS software runs on Windows and users may rename or re-zip files on other systems.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileSet {
    /// Keyed by `normalize_key(path)`; insertion order is not significant (BTreeMap keeps a
    /// stable, sorted order for output).
    files: BTreeMap<String, File>,
}

/// Normalizes a path for storage: backslashes to '/', no leading "./" or '/', no empty segments.
pub fn normalize_path(path: &str) -> String {
    path.replace('\\', "/")
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect::<Vec<_>>()
        .join("/")
}

fn normalize_key(path: &str) -> String {
    normalize_path(path).to_lowercase()
}

impl FileSet {
    pub fn new() -> Self {
        FileSet::default()
    }

    /// Adds a file. If a file with the same normalized path exists, it is replaced and a
    /// [`Code::DuplicateFile`] warning is recorded.
    pub fn insert(&mut self, path: &str, bytes: Vec<u8>, diags: &mut Diagnostics) {
        let path = normalize_path(path);
        let key = path.to_lowercase();
        if let Some(old) = self.files.get(&key) {
            diags.push(
                Diagnostic::new(
                    Code::DuplicateFile,
                    format!(
                        "\"{}\" and \"{}\" have the same name; using the last one",
                        old.path, path
                    ),
                )
                .file(path.clone()),
            );
        }
        self.files.insert(key, File { path, bytes });
    }

    /// Adds or replaces a file without reporting duplicates (for drivers building output).
    pub fn put(&mut self, path: &str, bytes: Vec<u8>) {
        let path = normalize_path(path);
        self.files.insert(path.to_lowercase(), File { path, bytes });
    }

    /// Looks a file up by exact relative path, ignoring case.
    pub fn get(&self, path: &str) -> Option<&File> {
        self.files.get(&normalize_key(path))
    }

    /// Looks a file up by file name alone (ignoring case and directories), e.g. "channels.csv"
    /// finds "Export/Channels.CSV". If several match, the one with the shortest path wins.
    pub fn find_name(&self, name: &str) -> Option<&File> {
        let name = name.to_lowercase();
        self.files
            .values()
            .filter(|f| f.name().to_lowercase() == name)
            .min_by_key(|f| f.path.len())
    }

    pub fn iter(&self) -> impl Iterator<Item = &File> {
        self.files.values()
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// If every file is inside one common top-level directory, removes that directory from all
    /// paths (a zipped export folder usually contains "MyExport/Channels.csv").
    pub fn strip_common_prefix(&mut self) {
        let mut prefix: Option<&str> = None;
        for f in self.files.values() {
            let Some((first, _)) = f.path.split_once('/') else {
                return; // a file at the top level: nothing to strip
            };
            match prefix {
                None => prefix = Some(first),
                Some(p) if p == first => {}
                Some(_) => return,
            }
        }
        let Some(prefix) = prefix.map(|p| format!("{p}/")) else {
            return;
        };
        let files = std::mem::take(&mut self.files);
        for (_, f) in files {
            let path = f.path.strip_prefix(&prefix).unwrap_or(&f.path).to_string();
            self.files.insert(
                path.to_lowercase(),
                File {
                    path,
                    bytes: f.bytes,
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_ignores_case_and_separators() {
        let mut d = Diagnostics::new();
        let mut fs = FileSet::new();
        fs.insert("Export\\Channels.CSV", b"x".to_vec(), &mut d);
        assert!(fs.get("export/channels.csv").is_some());
        assert_eq!(
            fs.find_name("CHANNELS.csv").unwrap().path,
            "Export/Channels.CSV"
        );
        fs.insert("./export/channels.csv", b"y".to_vec(), &mut d);
        assert_eq!(fs.len(), 1);
        assert_eq!(d.len(), 1);
        assert_eq!(fs.get("Export/Channels.csv").unwrap().bytes, b"y");
    }

    #[test]
    fn strips_single_top_level_folder() {
        let mut d = Diagnostics::new();
        let mut fs = FileSet::new();
        fs.insert("basic/Channels.csv", vec![], &mut d);
        fs.insert("basic/Zones.csv", vec![], &mut d);
        fs.strip_common_prefix();
        assert!(fs.get("Channels.csv").is_some());
        let mut mixed = FileSet::new();
        mixed.insert("a/x.csv", vec![], &mut d);
        mixed.insert("y.csv", vec![], &mut d);
        mixed.strip_common_prefix();
        assert!(mixed.get("a/x.csv").is_some());
    }
}
