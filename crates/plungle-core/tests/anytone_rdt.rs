//! Tests of the Anytone `.rdt` drivers against the CPS save files in `fixtures/anytone_d878uv/`.
//!
//! The layout was worked out from these files alone; the CSV exports of the same codeplugs
//! (`basic/`, and `rmham.../Export/` from the D578UV CPS) are the oracle for what each field
//! means.

// Integration tests are outside `cfg(test)`, so clippy.toml's allowances do not apply.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use plungle_core::diagnostics::{Code, Diagnostics, Severity};
use plungle_core::drivers::{self, Detection, Driver, GenerateOptions, ParseOptions};
use plungle_core::json;
use plungle_core::model::{Codeplug, Mode};
use plungle_core::package::FileSet;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/anytone_d878uv");
const RMHAM: &str = "rmham_anytone_2024-11-27";

/// (driver id, fixture file) for every supported revision.
const FILES: [(&str, &str); 5] = [
    ("anytone_d878uv_rdt", "basic.rdt"),
    (
        "anytone_d878uvii_rdt",
        "rmham_anytone_2024-11-27/RMHAM_Anytone_878_Sample_2024-11-27.rdt",
    ),
    (
        "anytone_d578uv_rdt",
        "rmham_anytone_2024-11-27/RMHAM_Anytone_578_Sample_2024-11-27.rdt",
    ),
    (
        "anytone_d868uv_rdt",
        "rmham_anytone_2024-11-27/RMHAM_Anytone_868_Sample_2024-11-27.rdt",
    ),
    (
        "anytone_d168uv_rdt",
        "rmham_anytone_2024-11-27/RMHAM_Anytone_168_Sample_2024-11-27.rdt",
    ),
];

fn driver(id: &str) -> &'static dyn Driver {
    drivers::find(id).expect("driver is registered")
}

fn file(path: &str) -> FileSet {
    let bytes = std::fs::read(format!("{FIXTURES}/{path}")).unwrap();
    let name = path.rsplit('/').next().unwrap();
    let mut files = FileSet::new();
    files.put(name, bytes);
    files
}

fn csv(dir: &str) -> FileSet {
    let mut files = FileSet::new();
    for entry in std::fs::read_dir(format!("{FIXTURES}/{dir}")).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().to_string();
        let upper = name.to_uppercase();
        if upper.ends_with(".CSV") || upper.ends_with(".LST") {
            files.put(&name, std::fs::read(entry.path()).unwrap());
        }
    }
    files
}

fn parse(id: &str, files: &FileSet) -> (Codeplug, Diagnostics) {
    let mut diags = Diagnostics::new();
    let codeplug = driver(id)
        .parse(files, &ParseOptions::default(), &mut diags)
        .unwrap_or_else(|e| panic!("{id}: {:?}", e.0));
    (codeplug, diags)
}

fn generate(id: &str, codeplug: &Codeplug) -> (FileSet, Diagnostics) {
    let mut diags = Diagnostics::new();
    let files = driver(id)
        .generate(codeplug, &GenerateOptions::default(), &mut diags)
        .unwrap_or_else(|e| panic!("{id}: {:?}", e.0));
    (files, diags)
}

fn only_bytes(files: &FileSet) -> Vec<u8> {
    assert_eq!(files.len(), 1);
    files.iter().next().unwrap().bytes.clone()
}

fn problems(diags: &Diagnostics) -> Vec<String> {
    diags
        .iter()
        .filter(|d| d.severity != Severity::Info)
        .map(|d| format!("{} {}", d.code.id(), d.message))
        .collect()
}

#[test]
fn each_file_is_detected_by_its_own_driver_only() {
    for (id, path) in FILES {
        let files = file(path);
        for d in drivers::all() {
            let expected = if d.info().id == id {
                Detection::Certain
            } else {
                Detection::No
            };
            assert_eq!(d.detect(&files), expected, "{} on {path}", d.info().id);
        }
    }
}

#[test]
fn every_fixture_round_trips_byte_for_byte() {
    for (id, path) in FILES {
        let input = file(path);
        let (codeplug, read_diags) = parse(id, &input);
        assert!(!codeplug.channels.is_empty(), "{id}");
        let (output, diags) = generate(id, &codeplug);
        assert_eq!(
            output.iter().next().unwrap().path,
            path.rsplit('/').next().unwrap()
        );
        assert!(
            only_bytes(&output) == input.iter().next().unwrap().bytes,
            "{id}: output differs from the input"
        );
        assert!(problems(&diags).is_empty(), "{id}: {:?}", problems(&diags));
        // Also through plungle JSON, as the web app and the CLI keep it.
        let text = json::write(&codeplug).unwrap();
        let mut json_diags = Diagnostics::new();
        let back = json::read("codeplug.json", &text, &mut json_diags).unwrap();
        let (output, _) = generate(id, &back);
        assert!(
            only_bytes(&output) == input.iter().next().unwrap().bytes,
            "{id} via JSON"
        );
        let _ = read_diags;
    }
}

/// The `.rdt` and the CSV export of the same codeplug give the same model (apart from what only
/// one of them has).
fn assert_same_as_csv(id: &str, rdt: &str, csv_dir: &str) {
    let (from_rdt, _) = parse(id, &file(rdt));
    let (from_csv, _) = parse("anytone_x78", &csv(csv_dir));
    assert_eq!(
        from_rdt.channels.len(),
        from_csv.channels.len(),
        "channel count"
    );
    for (a, b) in from_rdt.channels.iter().zip(&from_csv.channels) {
        let at = format!("channel {}", a.name);
        assert_eq!(a.name, b.name, "{at}");
        assert_eq!(a.rx_frequency, b.rx_frequency, "{at}");
        assert_eq!(a.tx_frequency, b.tx_frequency, "{at}");
        assert_eq!(a.rx_only, b.rx_only, "{at}");
        assert_eq!(a.power, b.power, "{at}");
        assert_eq!(a.tx_permit, b.tx_permit, "{at}");
        assert_eq!(a.mode, b.mode, "{at}");
        let scan = |c: &Codeplug, id: &Option<_>| {
            id.as_ref()
                .and_then(|i| c.scan_lists.iter().find(|s| &s.id == i))
                .map(|s| s.name.clone())
        };
        assert_eq!(
            scan(&from_rdt, &a.scan.scan_list),
            scan(&from_csv, &b.scan.scan_list),
            "{at}"
        );
    }
    let names = |c: &Codeplug| -> Vec<String> { c.zones.iter().map(|z| z.name.clone()).collect() };
    assert_eq!(names(&from_rdt), names(&from_csv));
    for (a, b) in from_rdt.zones.iter().zip(&from_csv.zones) {
        assert_eq!(a.channels, b.channels, "zone {}", a.name);
    }
    for (a, b) in from_rdt.scan_lists.iter().zip(&from_csv.scan_lists) {
        assert_eq!(a.name, b.name);
        assert_eq!(a.channels, b.channels, "scan list {}", a.name);
    }
    assert_eq!(from_rdt.talkgroups.len(), from_csv.talkgroups.len());
    for (a, b) in from_rdt.talkgroups.iter().zip(&from_csv.talkgroups) {
        assert_eq!(
            (&a.name, a.number, a.call_type, a.alert),
            (&b.name, b.number, b.call_type, b.alert)
        );
    }
    for (a, b) in from_rdt
        .talkgroup_lists
        .iter()
        .zip(&from_csv.talkgroup_lists)
    {
        assert_eq!((&a.name, &a.talkgroups), (&b.name, &b.talkgroups));
    }
    for (a, b) in from_rdt.radio_ids.iter().zip(&from_csv.radio_ids) {
        assert_eq!((&a.name, a.number), (&b.name, b.number));
    }
}

#[test]
fn d878uv_file_matches_its_csv_export() {
    assert_same_as_csv("anytone_d878uv_rdt", "basic.rdt", "basic");
}

#[test]
fn d578uv_file_matches_its_csv_export() {
    assert_same_as_csv(
        "anytone_d578uv_rdt",
        &format!("{RMHAM}/RMHAM_Anytone_578_Sample_2024-11-27.rdt"),
        &format!("{RMHAM}/Export"),
    );
}

#[test]
fn a_codeplug_from_csv_is_written_from_the_template_and_reads_back() {
    let (from_csv, _) = parse("anytone_x78", &csv("basic"));
    for (id, _) in FILES {
        let (output, diags) = generate(id, &from_csv);
        assert!(diags.iter().any(|d| d.code == Code::DefaultApplied), "{id}");
        assert_eq!(output.iter().next().unwrap().path, "codeplug.rdt");
        let (back, _) = parse(id, &output);
        assert_eq!(back.channels.len(), from_csv.channels.len(), "{id}");
        for (a, b) in back.channels.iter().zip(&from_csv.channels) {
            assert_eq!(a.name, b.name, "{id}");
            assert_eq!(
                (a.rx_frequency, a.tx_frequency),
                (b.rx_frequency, b.tx_frequency)
            );
            assert_eq!(a.rx_only, b.rx_only);
            assert_eq!(a.tx_permit, b.tx_permit, "{id} {}", a.name);
            match (&a.mode, &b.mode) {
                (Mode::Fm(x), Mode::Fm(y)) => {
                    assert_eq!((x.bandwidth, x.tx_tone), (y.bandwidth, y.tx_tone));
                    assert_eq!(x.rx_tone, y.rx_tone, "{id} {}", a.name);
                }
                (Mode::Dmr(x), Mode::Dmr(y)) => assert_eq!(x, y, "{id} {}", a.name),
                _ => panic!("{id}: mode of {} changed", a.name),
            }
        }
        assert_eq!(back.zones.len(), from_csv.zones.len());
        assert_eq!(back.talkgroups.len(), from_csv.talkgroups.len());
        // Written again by the same driver, the file is stable.
        let (again, _) = generate(id, &back);
        assert!(only_bytes(&again) == only_bytes(&output), "{id} not stable");
    }
}

#[test]
fn another_revision_is_rejected_with_an_explanation() {
    let mut bytes = std::fs::read(format!("{FIXTURES}/basic.rdt")).unwrap();
    bytes[..5].copy_from_slice(b"V1301");
    let len = bytes.len();
    bytes[len - 5..].copy_from_slice(b"V1301");
    let mut files = FileSet::new();
    files.put("new.rdt", bytes);
    let d = driver("anytone_d878uv_rdt");
    assert_eq!(d.detect(&files), Detection::Possible);
    let error = d
        .parse(&files, &ParseOptions::default(), &mut Diagnostics::new())
        .unwrap_err();
    assert_eq!(error.0.code, Code::WrongFormat);
    assert!(error.0.message.contains("V1301"), "{}", error.0.message);
    assert!(error.0.help.as_deref().unwrap_or("").contains("V1299"));
}

#[test]
fn damaged_files_never_panic() {
    let original = std::fs::read(format!("{FIXTURES}/basic.rdt")).unwrap();
    let d = driver("anytone_d878uv_rdt");
    // Cut short at many points, and with single bytes changed.
    for cut in (0..original.len()).step_by(997) {
        let mut files = FileSet::new();
        files.put("x.rdt", original[..cut].to_vec());
        let _ = d.parse(&files, &ParseOptions::default(), &mut Diagnostics::new());
    }
    for at in (0..original.len()).step_by(61) {
        let mut bytes = original.clone();
        bytes[at] ^= 0xa5;
        let mut files = FileSet::new();
        files.put("x.rdt", bytes);
        if let Ok(codeplug) = d.parse(&files, &ParseOptions::default(), &mut Diagnostics::new()) {
            let _ = d.generate(
                &codeplug,
                &GenerateOptions::default(),
                &mut Diagnostics::new(),
            );
        }
    }
}
