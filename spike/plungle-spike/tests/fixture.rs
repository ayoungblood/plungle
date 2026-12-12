use plungle_spike::{InFile, process};
use std::path::PathBuf;

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/opengd77_rt3s/basic")
}

fn load() -> Vec<InFile> {
    std::fs::read_dir(fixture_dir())
        .unwrap()
        .map(|e| e.unwrap().path())
        .map(|p| InFile { name: p.file_name().unwrap().to_string_lossy().into(), bytes: std::fs::read(&p).unwrap() })
        .collect()
}

#[test]
fn fixture_files() {
    let out = process(load());
    assert!(out.report.channels > 10, "{:?}", out.report.diagnostics);
    #[cfg(feature = "ods")]
    assert_eq!(out.report.ods_roundtrip_channels, Some(out.report.channels));
    assert_eq!(out.report.zip_roundtrip_files, Some(6));
    assert!(out.report.diagnostics.iter().all(|d| d.severity != "error"), "{:?}", out.report.diagnostics);
}

#[test]
fn fixture_as_zip_and_garbage() {
    let first = process(load());
    let zipped = process(vec![InFile { name: "x.zip".into(), bytes: first.zip.clone() }]);
    assert_eq!(zipped.report.channels, first.report.channels);
    let garbage = process(vec![
        InFile { name: "Channels.csv".into(), bytes: (0..=255u8).cycle().take(5000).collect() },
        InFile { name: "bad.zip".into(), bytes: b"PK\x03\x04garbage".to_vec() },
    ]);
    assert!(garbage.report.diagnostics.iter().any(|d| d.severity == "error"));
}

#[test]
fn zip_path_traversal_is_skipped() {
    use std::io::{Cursor, Write};
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let o = zip::write::SimpleFileOptions::default();
    for name in ["../evil.csv", "/abs.csv", "C:/win.csv", "a/../../b.csv", "ok/Channels.csv"] {
        w.start_file(name, o).unwrap();
        w.write_all(b"x").unwrap();
    }
    let bytes = w.finish().unwrap().into_inner();
    let out = process(vec![InFile { name: "t.zip".into(), bytes }]);
    let names: Vec<_> = out.report.files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["ok/Channels.csv"]);
    assert_eq!(out.report.diagnostics.iter().filter(|d| d.message.contains("unsafe")).count(), 4);
}
