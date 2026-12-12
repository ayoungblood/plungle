//! Zip archives: unpacking uploads into a [`FileSet`] and packing output for download.

use std::io::{Cursor, Read, Write};

use zip::result::ZipError;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipArchive, ZipWriter};

use crate::diagnostics::{Code, Diagnostic, Diagnostics, Fatal};
use crate::package::{File, FileSet};

/// Limits that protect against zip bombs and absurd uploads.
#[derive(Debug, Clone, Copy)]
pub struct ZipLimits {
    pub max_files: usize,
    /// Total uncompressed size of all entries.
    pub max_total_bytes: u64,
}

impl Default for ZipLimits {
    fn default() -> Self {
        ZipLimits {
            max_files: 1_000,
            max_total_bytes: 64 * 1024 * 1024,
        }
    }
}

/// Unpacks a zip archive into a [`FileSet`]. Directory entries are ignored; unsafe paths
/// (absolute, drive letters, `..`) are skipped with [`crate::Code::UnsafeZipPath`]; macOS
/// resource forks (`__MACOSX/`, `._*`) and `.DS_Store` are skipped silently; a single common
/// top-level folder is stripped. Fails with [`crate::Code::BadZip`] or
/// [`crate::Code::ZipTooLarge`].
///
/// `name` is the archive's own file name, used in messages. The limits count every entry in the
/// archive for `max_files`, and the bytes actually unpacked for `max_total_bytes`: sizes stated in
/// the zip's headers are not trusted, so unpacking stops as soon as the limit is passed.
pub fn read_zip(
    name: &str,
    bytes: &[u8],
    limits: ZipLimits,
    diags: &mut Diagnostics,
) -> Result<FileSet, Fatal> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|e| bad_zip(name, &e))?;

    if archive.len() > limits.max_files {
        return Err(too_large(
            name,
            format!(
                "it contains {} files, and plungle accepts at most {}",
                archive.len(),
                limits.max_files
            ),
        ));
    }

    let mut files = FileSet::new();
    let mut total: u64 = 0;
    for index in 0..archive.len() {
        let info = entry_info(&mut archive, index).map_err(|e| bad_zip(name, &e))?;

        if info.is_dir || is_macos_junk(&info.path) {
            continue;
        }
        if info.encrypted {
            return Err(encrypted_zip(name, &info.path));
        }
        if info.is_symlink || !is_safe_path(&info.path) {
            diags.push(
                Diagnostic::new(
                    Code::UnsafeZipPath,
                    format!(
                        "Skipped \"{}\" in \"{name}\" because its path is not a plain relative path",
                        info.path
                    ),
                )
                .file(name)
                .help("Files must be inside the zip without absolute paths or \"..\" in their names."),
            );
            continue;
        }

        // Read at most one byte more than the room left, so exceeding the limit is detected
        // without ever holding more than the limit in memory.
        let room = limits.max_total_bytes.saturating_sub(total);
        let mut entry = archive.by_index(index).map_err(|e| bad_zip(name, &e))?;
        let mut data = Vec::new();
        entry
            .by_ref()
            .take(room.saturating_add(1))
            .read_to_end(&mut data)
            .map_err(|e| {
                log::debug!("zip entry \"{}\" unreadable: {e}", info.path);
                damaged_entry(name, &info.path)
            })?;
        total = total.saturating_add(data.len() as u64);
        if total > limits.max_total_bytes {
            return Err(too_large(
                name,
                format!(
                    "its files add up to more than {} MB when unpacked",
                    limits.max_total_bytes / (1024 * 1024)
                ),
            ));
        }
        files.insert(&info.path, data, diags);
    }

    files.strip_common_prefix();
    Ok(files)
}

/// What the zip's directory says about one entry (read without unpacking it).
struct EntryInfo {
    /// The entry's name with '/' separators (the zip format's own separator; some old tools
    /// write '\\', which later checks also handle).
    path: String,
    is_dir: bool,
    is_symlink: bool,
    encrypted: bool,
}

fn entry_info(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    index: usize,
) -> Result<EntryInfo, ZipError> {
    // `by_index_raw` skips decompression and decryption, so password-protected entries can be
    // recognized instead of failing with an obscure error.
    let entry = archive.by_index_raw(index)?;
    // Names are normally UTF-8 (or CP437, which the zip crate converts). If it can't decide,
    // fall back to a lossy conversion so the entry is still handled (and probably reported).
    let path = match entry.name() {
        Ok(name) => name.into_owned(),
        Err(_) => String::from_utf8_lossy(entry.name_raw()).into_owned(),
    };
    Ok(EntryInfo {
        is_dir: entry.is_dir() || path.ends_with('/') || path.ends_with('\\'),
        is_symlink: entry.is_symlink(),
        encrypted: entry.encrypted(),
        path,
    })
}

/// Whether a path is only operating-system clutter that zips made on a Mac contain.
fn is_macos_junk(path: &str) -> bool {
    let path = path.replace('\\', "/");
    let mut parts = path.split('/').filter(|p| !p.is_empty());
    parts.clone().any(|p| p == "__MACOSX") || parts.next_back().is_some_and(is_junk_name)
}

fn is_junk_name(file_name: &str) -> bool {
    file_name == ".DS_Store" || file_name.starts_with("._")
}

/// Whether a zip entry path stays inside the folder it is unpacked into: relative, no `..`
/// component, no drive letter, no NUL. Both '/' and '\\' count as separators, because Windows
/// tools write either.
fn is_safe_path(path: &str) -> bool {
    if path.contains('\0') || path.starts_with('/') || path.starts_with('\\') {
        return false;
    }
    // "C:" or "c:foo" at the start: a drive letter.
    let mut chars = path.chars();
    if let (Some(letter), Some(':')) = (chars.next(), chars.next())
        && letter.is_ascii_alphabetic()
    {
        return false;
    }
    let mut components = path.split(['/', '\\']).filter(|c| !c.is_empty());
    // A path with no components at all (e.g. "/" or "") is not a file.
    components.clone().next().is_some() && !components.any(|c| c == "..")
}

/// The fatal error for an archive that cannot be read at all.
fn bad_zip(name: &str, error: &ZipError) -> Fatal {
    // The library's wording is technical; keep it for developers only.
    log::debug!("zip \"{name}\" unreadable: {error}");
    Diagnostic::new(
        Code::BadZip,
        format!("\"{name}\" is not a valid zip file, or it is damaged or incomplete"),
    )
    .file(name)
    .help(
        "Check that the download or copy finished, then create the zip again. You can also \
         unzip it yourself and select the files inside.",
    )
    .into()
}

fn damaged_entry(name: &str, entry: &str) -> Fatal {
    Diagnostic::new(
        Code::BadZip,
        format!("\"{entry}\" inside \"{name}\" is damaged and could not be unpacked"),
    )
    .file(name)
    .help("Create the zip again from the original files.")
    .into()
}

fn encrypted_zip(name: &str, entry: &str) -> Fatal {
    Diagnostic::new(
        Code::BadZip,
        format!(
            "\"{name}\" is password-protected (\"{entry}\" is encrypted), so it cannot be read"
        ),
    )
    .file(name)
    .help("Create the zip again without a password.")
    .into()
}

fn too_large(name: &str, why: String) -> Fatal {
    Diagnostic::new(
        Code::ZipTooLarge,
        format!("\"{name}\" is too large to unpack: {why}"),
    )
    .file(name)
    .help(
        "A codeplug export is normally a few small text files. Check that this is the right \
         zip, or select only the export files.",
    )
    .into()
}

/// Packs a [`FileSet`] into a zip archive (deflate, fixed 1980-01-01 timestamps so output is
/// reproducible and no clock is read). Entries are sorted by path. Fails with
/// [`crate::Code::ZipWriteFailed`].
pub fn write_zip(files: &FileSet) -> Result<Vec<u8>, Fatal> {
    // `SimpleFileOptions::default()` would use the current time if the zip crate's `time`
    // feature were enabled (it is not, and the clock panics in WebAssembly), so the timestamp is
    // always set explicitly.
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(DateTime::default())
        .unix_permissions(0o644);

    let mut sorted: Vec<&File> = files.iter().collect();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));

    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for file in sorted {
        writer
            .start_file(file.path.as_str(), options)
            .map_err(|e| write_failed(Some(&file.path), &e.to_string()))?;
        writer
            .write_all(&file.bytes)
            .map_err(|e| write_failed(Some(&file.path), &e.to_string()))?;
    }
    let cursor = writer
        .finish()
        .map_err(|e| write_failed(None, &e.to_string()))?;
    Ok(cursor.into_inner())
}

fn write_failed(entry: Option<&str>, reason: &str) -> Fatal {
    log::debug!("zip write failed: {reason}");
    let message = match entry {
        Some(entry) => format!("Could not add \"{entry}\" to the zip archive"),
        None => "Could not finish the zip archive".to_string(),
    };
    Diagnostic::new(Code::ZipWriteFailed, message)
        .help("Try again; if it keeps failing, report it as a bug.")
        .into()
}

/// Whether the bytes start with the zip local-file-header signature.
pub fn looks_like_zip(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Severity;

    /// Builds a zip with the given entries (`None` data = directory entry), using the zip crate
    /// directly so tests can create names that `write_zip` would never produce.
    fn make_zip(entries: &[(&str, Option<&[u8]>)], method: CompressionMethod) -> Vec<u8> {
        let options = SimpleFileOptions::default()
            .compression_method(method)
            .last_modified_time(DateTime::default());
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in entries {
            match data {
                Some(data) => {
                    writer.start_file(*name, options).unwrap();
                    writer.write_all(data).unwrap();
                }
                None => writer.add_directory(*name, options).unwrap(),
            }
        }
        writer.finish().unwrap().into_inner()
    }

    fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let entries: Vec<_> = entries.iter().map(|(n, d)| (*n, Some(*d))).collect();
        make_zip(&entries, CompressionMethod::Deflated)
    }

    fn read(bytes: &[u8]) -> (Result<FileSet, Fatal>, Diagnostics) {
        read_with(bytes, ZipLimits::default())
    }

    fn read_with(bytes: &[u8], limits: ZipLimits) -> (Result<FileSet, Fatal>, Diagnostics) {
        let mut diags = Diagnostics::new();
        let result = read_zip("export.zip", bytes, limits, &mut diags);
        (result, diags)
    }

    fn paths(files: &FileSet) -> Vec<String> {
        files.iter().map(|f| f.path.clone()).collect()
    }

    fn code_of(result: Result<FileSet, Fatal>) -> Code {
        result.unwrap_err().0.code
    }

    // --- round trips -----------------------------------------------------------------------

    #[test]
    fn write_then_read_round_trips() {
        let mut files = FileSet::new();
        files.put("Channels.csv", b"Name,Freq\r\nLocal,146.52\r\n".to_vec());
        files.put("Sub/Zones.csv", "Zone\r\nCafé\r\n".as_bytes().to_vec());
        files.put("empty.txt", Vec::new());
        let bytes = write_zip(&files).unwrap();
        assert!(looks_like_zip(&bytes));

        let (result, diags) = read(&bytes);
        assert_eq!(result.unwrap(), files);
        assert!(diags.is_empty());
    }

    #[test]
    fn empty_file_set_round_trips() {
        let bytes = write_zip(&FileSet::new()).unwrap();
        assert!(looks_like_zip(&bytes));
        let (result, diags) = read(&bytes);
        assert!(result.unwrap().is_empty());
        assert!(diags.is_empty());
    }

    #[test]
    fn written_zip_is_reproducible_sorted_and_dated_1980() {
        let mut files = FileSet::new();
        files.put("b.csv", b"2".to_vec());
        files.put("A.csv", b"1".to_vec());
        files.put("c/d.csv", b"3".to_vec());
        let first = write_zip(&files).unwrap();
        assert_eq!(first, write_zip(&files).unwrap());

        // First local header: signature, then time (offset 10) and date (offset 12) in DOS
        // format. 1980-01-01 00:00 is time 0, date (0 << 9) | (1 << 5) | 1 = 33.
        assert_eq!(&first[10..14], &[0, 0, 33, 0]);

        let mut archive = ZipArchive::new(Cursor::new(first.as_slice())).unwrap();
        let names: Vec<String> = (0..archive.len())
            .map(|i| {
                archive
                    .by_index_raw(i)
                    .unwrap()
                    .name()
                    .unwrap()
                    .into_owned()
            })
            .collect();
        assert_eq!(names, vec!["A.csv", "b.csv", "c/d.csv"]);
    }

    #[test]
    fn fixture_folder_round_trips() {
        let dir = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/opengd77_rt3s/basic"
        );
        let mut files = FileSet::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            files.put(&name, std::fs::read(&path).unwrap());
        }
        assert!(files.len() >= 6);
        let bytes = write_zip(&files).unwrap();
        let (result, diags) = read(&bytes);
        assert_eq!(result.unwrap(), files);
        assert!(diags.is_empty());
    }

    // --- layout handling -------------------------------------------------------------------

    #[test]
    fn single_top_level_folder_is_stripped() {
        let bytes = zip_of(&[
            ("MyExport/Channels.csv", b"a"),
            ("MyExport/Zones.csv", b"b"),
        ]);
        let (result, _) = read(&bytes);
        assert_eq!(paths(&result.unwrap()), vec!["Channels.csv", "Zones.csv"]);
    }

    #[test]
    fn folders_are_kept_when_there_is_no_single_top_folder() {
        let bytes = zip_of(&[("a/x.csv", b"a"), ("b/y.csv", b"b")]);
        let (result, _) = read(&bytes);
        assert_eq!(paths(&result.unwrap()), vec!["a/x.csv", "b/y.csv"]);
    }

    #[test]
    fn macos_junk_and_directories_are_skipped_silently() {
        let bytes = make_zip(
            &[
                ("Export/", None),
                ("Export/Channels.csv", Some(b"a")),
                ("Export/.DS_Store", Some(b"junk")),
                ("Export/._Channels.csv", Some(b"fork")),
                ("__MACOSX/", None),
                ("__MACOSX/Export/._Channels.csv", Some(b"fork")),
                (".DS_Store", Some(b"junk")),
            ],
            CompressionMethod::Deflated,
        );
        let (result, diags) = read(&bytes);
        // With the junk gone, "Export/" is the single top-level folder and is stripped.
        assert_eq!(paths(&result.unwrap()), vec!["Channels.csv"]);
        assert!(diags.is_empty(), "{diags:?}");
    }

    #[test]
    fn duplicate_names_are_reported() {
        let bytes = zip_of(&[("a.csv", b"1"), ("A.csv", b"2")]);
        let (result, diags) = read(&bytes);
        let files = result.unwrap();
        assert_eq!(files.len(), 1);
        assert!(diags.iter().any(|d| d.code == Code::DuplicateFile));
    }

    // --- unsafe paths ----------------------------------------------------------------------

    #[test]
    fn unsafe_paths_are_skipped_with_a_warning() {
        let bytes = zip_of(&[
            ("../evil.csv", b"x"),
            ("a/../../evil.csv", b"x"),
            ("/abs/evil.csv", b"x"),
            ("C:/evil.csv", b"x"),
            ("c:evil.csv", b"x"),
            ("..\\evil.csv", b"x"),
            ("\\\\server\\share\\evil.csv", b"x"),
            ("dir\\..\\..\\evil.csv", b"x"),
            ("good.csv", b"ok"),
        ]);
        let (result, diags) = read(&bytes);
        assert_eq!(paths(&result.unwrap()), vec!["good.csv"]);
        let warnings: Vec<_> = diags
            .iter()
            .filter(|d| d.code == Code::UnsafeZipPath)
            .collect();
        assert_eq!(warnings.len(), 8, "{diags:?}");
        assert!(warnings.iter().all(|d| d.severity == Severity::Warning));
        assert!(
            warnings
                .iter()
                .all(|d| d.location.file.as_deref() == Some("export.zip"))
        );
        assert!(warnings[0].message.contains("../evil.csv"));
    }

    #[test]
    fn inner_dotdot_that_stays_inside_is_still_rejected() {
        // Strict on purpose: "a/../b" has no legitimate use in a CPS export.
        assert!(!is_safe_path("a/../b.csv"));
        assert!(is_safe_path("a/b..c/d.csv"));
        assert!(is_safe_path("My Export/Channel List.CSV"));
        assert!(!is_safe_path(""));
        assert!(!is_safe_path("/"));
        assert!(!is_safe_path("a\0b"));
    }

    // --- limits ----------------------------------------------------------------------------

    #[test]
    fn too_many_files_is_rejected() {
        let bytes = zip_of(&[("a", b"1"), ("b", b"2"), ("c", b"3")]);
        let limits = ZipLimits {
            max_files: 2,
            max_total_bytes: 1 << 20,
        };
        let (result, _) = read_with(&bytes, limits);
        assert_eq!(code_of(result), Code::ZipTooLarge);
    }

    #[test]
    fn exactly_at_the_file_limit_is_accepted() {
        let bytes = zip_of(&[("a", b"1"), ("b", b"2")]);
        let limits = ZipLimits {
            max_files: 2,
            max_total_bytes: 1 << 20,
        };
        assert!(read_with(&bytes, limits).0.is_ok());
    }

    #[test]
    fn too_many_unpacked_bytes_is_rejected() {
        // 100 KB of zeros deflates to a few hundred bytes: a miniature zip bomb.
        let big = vec![0u8; 100_000];
        let bytes = zip_of(&[("big.csv", &big)]);
        assert!(bytes.len() < 2_000);
        let limits = ZipLimits {
            max_files: 10,
            max_total_bytes: 1_000,
        };
        let (result, _) = read_with(&bytes, limits);
        let Fatal(diag) = result.unwrap_err();
        assert_eq!(diag.code, Code::ZipTooLarge);
        assert!(diag.help.is_some());
    }

    #[test]
    fn total_is_summed_across_entries() {
        let bytes = zip_of(&[("a", &[1u8; 600]), ("b", &[2u8; 600])]);
        let limits = ZipLimits {
            max_files: 10,
            max_total_bytes: 1_000,
        };
        assert_eq!(code_of(read_with(&bytes, limits).0), Code::ZipTooLarge);
        let limits = ZipLimits {
            max_files: 10,
            max_total_bytes: 1_200,
        };
        assert!(
            read_with(&bytes, limits).0.is_ok(),
            "exactly at the limit is fine"
        );
    }

    #[test]
    fn default_limits_accept_normal_exports() {
        let limits = ZipLimits::default();
        assert!(limits.max_files >= 100);
        assert!(limits.max_total_bytes >= 1 << 20);
    }

    // --- bad input -------------------------------------------------------------------------

    #[test]
    fn garbage_is_a_bad_zip() {
        for bytes in [&b""[..], b"not a zip at all", &[0u8; 100], b"PK\x03\x04"] {
            let (result, _) = read(bytes);
            assert_eq!(code_of(result), Code::BadZip);
        }
    }

    #[test]
    fn truncated_zip_is_a_bad_zip() {
        let bytes = zip_of(&[("Channels.csv", &[b'x'; 5_000]), ("Zones.csv", b"y")]);
        for cut in [bytes.len() / 2, bytes.len() - 1, 30] {
            let (result, _) = read(bytes.get(..cut).unwrap());
            assert_eq!(code_of(result), Code::BadZip, "cut at {cut}");
        }
    }

    #[test]
    fn bad_zip_message_names_the_archive() {
        let (result, _) = read(b"junk");
        let Fatal(diag) = result.unwrap_err();
        assert!(diag.message.contains("export.zip"), "{}", diag.message);
        assert!(diag.help.is_some());
    }

    #[test]
    fn corrupted_entry_data_is_a_bad_zip() {
        // Stored (uncompressed) data so a flipped byte is caught by the checksum, not the decoder.
        let bytes = make_zip(
            &[("Channels.csv", Some(b"0123456789".as_slice()))],
            CompressionMethod::Stored,
        );
        let mut damaged = bytes.clone();
        let at = damaged
            .windows(10)
            .position(|w| w == b"0123456789")
            .unwrap();
        *damaged.get_mut(at + 3).unwrap() = b'X';
        let (result, _) = read(&damaged);
        assert_eq!(code_of(result), Code::BadZip);
    }

    #[test]
    fn encrypted_entries_are_reported() {
        let mut bytes = make_zip(
            &[("Channels.csv", Some(b"secret".as_slice()))],
            CompressionMethod::Stored,
        );
        // Set the "encrypted" bit in the general-purpose flags of the local header (offset 6)
        // and the central directory entry (offset 8 into it).
        *bytes.get_mut(6).unwrap() |= 1;
        let central = bytes.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
        *bytes.get_mut(central + 8).unwrap() |= 1;
        let (result, _) = read(&bytes);
        let Fatal(diag) = result.unwrap_err();
        assert_eq!(diag.code, Code::BadZip);
        assert!(diag.message.contains("password"), "{}", diag.message);
    }

    #[test]
    fn non_utf8_entry_names_are_handled() {
        // Write an ASCII placeholder name, then patch the byte to a lone Latin-1 "é" (0xE9),
        // which is not valid UTF-8, in both the local header and the central directory.
        let bytes = zip_of(&[("cafX.csv", b"ok")]);
        let patched: Vec<u8> = {
            let mut out = Vec::new();
            let mut i = 0;
            while i < bytes.len() {
                if bytes.get(i..i + 8) == Some(b"cafX.csv".as_slice()) {
                    out.extend_from_slice(b"caf\xE9.csv");
                    i += 8;
                } else {
                    out.push(*bytes.get(i).unwrap());
                    i += 1;
                }
            }
            out
        };
        let (result, _) = read(&patched);
        let files = result.unwrap();
        assert_eq!(files.len(), 1);
        let name = paths(&files).remove(0);
        assert!(name.starts_with("caf") && name.ends_with(".csv"), "{name}");
    }

    #[test]
    fn utf8_entry_names_are_kept() {
        let bytes = zip_of(&[("Zonas/Año.csv", b"ok"), ("Zonas/Café.csv", b"ok")]);
        let (result, _) = read(&bytes);
        assert_eq!(paths(&result.unwrap()), vec!["Año.csv", "Café.csv"]);
    }

    #[test]
    fn looks_like_zip_checks_the_signature() {
        assert!(looks_like_zip(b"PK\x03\x04rest"));
        assert!(looks_like_zip(b"PK\x05\x06"));
        assert!(!looks_like_zip(b"PK"));
        assert!(!looks_like_zip(b"Name,Zone"));
    }
}
