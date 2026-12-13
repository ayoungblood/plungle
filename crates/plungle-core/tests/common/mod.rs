//! Helpers shared by the selection and merge tests: the fixtures as codeplugs.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::collections::HashSet;

use plungle_core::bandplan::Bandplan;
use plungle_core::diagnostics::ItemKind;
use plungle_core::model::{Codeplug, Id, Mode};
use plungle_core::ops::{self, ImportOptions};
use plungle_core::package::FileSet;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures");

/// (driver id, fixture folder or file, file extensions to read).
pub const FIXTURE_SETS: [(&str, &str, &[&str]); 4] = [
    ("opengd77_rt3s", "opengd77_rt3s/basic", &["csv"]),
    ("anytone_x78", "anytone_d878uv/basic", &["csv", "lst"]),
    (
        "anytone_x78",
        "anytone_d878uv/rmham_anytone_2024-11-27/Export",
        &["csv", "lst"],
    ),
    ("chirp_generic", "chirp_generic/basic.csv", &["csv"]),
];

pub const OPENGD77: usize = 0;
pub const ANYTONE: usize = 1;
pub const RMHAM: usize = 2;
pub const CHIRP: usize = 3;

pub fn load_files(path: &str, extensions: &[&str]) -> FileSet {
    let root = format!("{FIXTURES}/{path}");
    let mut files = FileSet::new();
    if std::path::Path::new(&root).is_file() {
        let name = root.rsplit('/').next().unwrap().to_string();
        files.put(&name, std::fs::read(&root).unwrap());
        return files;
    }
    for entry in std::fs::read_dir(root).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().to_string();
        let extension = name.rsplit('.').next().unwrap().to_lowercase();
        if extensions.contains(&extension.as_str()) {
            files.put(&name, std::fs::read(entry.path()).unwrap());
        }
    }
    files
}

pub fn import_fixture(set: usize) -> Codeplug {
    let (driver, path, extensions) = FIXTURE_SETS[set];
    let options = ImportOptions {
        format: Some(driver.to_string()),
        encoding: None,
    };
    let outcome = ops::import(
        &load_files(path, extensions),
        &options,
        &Bandplan::default_us(),
    );
    outcome.value.expect("fixture imports").codeplug
}

pub fn id(s: &str) -> Id {
    Id::new(s)
}

pub fn ids(items: &[&str]) -> Vec<Id> {
    items.iter().map(|s| Id::new(*s)).collect()
}

/// Every id of every kind: (kind, id).
pub fn all_ids(cp: &Codeplug) -> Vec<(ItemKind, Id)> {
    let mut all = Vec::new();
    all.extend(
        cp.channels
            .iter()
            .map(|i| (ItemKind::Channel, i.id.clone())),
    );
    all.extend(cp.zones.iter().map(|i| (ItemKind::Zone, i.id.clone())));
    all.extend(
        cp.scan_lists
            .iter()
            .map(|i| (ItemKind::ScanList, i.id.clone())),
    );
    all.extend(
        cp.talkgroups
            .iter()
            .map(|i| (ItemKind::Talkgroup, i.id.clone())),
    );
    all.extend(
        cp.talkgroup_lists
            .iter()
            .map(|i| (ItemKind::TalkgroupList, i.id.clone())),
    );
    all.extend(
        cp.radio_ids
            .iter()
            .map(|i| (ItemKind::RadioId, i.id.clone())),
    );
    all
}

/// Asserts that ids are unique within each kind and every reference resolves.
pub fn assert_consistent(cp: &Codeplug) {
    let all = all_ids(cp);
    let unique: HashSet<_> = all.iter().collect();
    assert_eq!(unique.len(), all.len(), "duplicate ids");
    let has = |kind: ItemKind, id: &Id| unique.contains(&(kind, id.clone()));
    for z in &cp.zones {
        for c in &z.channels {
            assert!(has(ItemKind::Channel, c), "zone {} -> channel {c}", z.id);
        }
    }
    for s in &cp.scan_lists {
        for c in &s.channels {
            assert!(
                has(ItemKind::Channel, c),
                "scan list {} -> channel {c}",
                s.id
            );
        }
    }
    for l in &cp.talkgroup_lists {
        for t in &l.talkgroups {
            assert!(
                has(ItemKind::Talkgroup, t),
                "tg list {} -> talkgroup {t}",
                l.id
            );
        }
    }
    for ch in &cp.channels {
        if let Some(s) = &ch.scan.scan_list {
            assert!(
                has(ItemKind::ScanList, s),
                "channel {} -> scan list {s}",
                ch.id
            );
        }
        if let Mode::Dmr(dmr) = &ch.mode {
            if let Some(t) = &dmr.talkgroup {
                assert!(
                    has(ItemKind::Talkgroup, t),
                    "channel {} -> talkgroup {t}",
                    ch.id
                );
            }
            if let Some(l) = &dmr.talkgroup_list {
                assert!(
                    has(ItemKind::TalkgroupList, l),
                    "channel {} -> tg list {l}",
                    ch.id
                );
            }
            if let Some(r) = &dmr.radio_id {
                assert!(
                    has(ItemKind::RadioId, r),
                    "channel {} -> radio id {r}",
                    ch.id
                );
            }
        }
    }
}
