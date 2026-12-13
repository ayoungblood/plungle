//! Tests of the codeplug editor core (`plungle_core::edit`): every command, undo/redo, view
//! deltas, sorting, the values round trip on the real fixtures, and a random command sequence
//! that must never panic or leave a dangling reference.

// Integration tests are outside `cfg(test)`, so clippy.toml's allowances do not apply.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::collections::{HashMap, HashSet};

use plungle_core::bandplan::Bandplan;
use plungle_core::diagnostics::{Code, Diagnostics, ItemKind, Severity};
use plungle_core::edit::{self, Applied, Edit, FieldType, Session, ViewDelta, ViewRow};
use plungle_core::model::{Codeplug, Id, Mode};
use plungle_core::ops::{self, ImportOptions, Output};
use plungle_core::package::FileSet;
use plungle_core::values::Timeout;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures");

const ALL_KINDS: [ItemKind; 6] = [
    ItemKind::Channel,
    ItemKind::Zone,
    ItemKind::ScanList,
    ItemKind::Talkgroup,
    ItemKind::TalkgroupList,
    ItemKind::RadioId,
];

// --- helpers ---------------------------------------------------------------------------------

/// (driver id, fixture folder or file, file extensions to read).
const FIXTURE_SETS: [(&str, &str, &[&str]); 4] = [
    ("opengd77_rt3s", "opengd77_rt3s/basic", &["csv"]),
    ("anytone_x78", "anytone_d878uv/basic", &["csv", "lst"]),
    (
        "anytone_x78",
        "anytone_d878uv/rmham_anytone_2024-11-27/Export",
        &["csv", "lst"],
    ),
    ("chirp_generic", "chirp_generic/basic.csv", &["csv"]),
];

fn load_files(path: &str, extensions: &[&str]) -> FileSet {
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

fn import_fixture(set: (&str, &str, &[&str])) -> Codeplug {
    let options = ImportOptions {
        format: Some(set.0.to_string()),
        encoding: None,
    };
    let outcome = ops::import(&load_files(set.1, set.2), &options, &Bandplan::default_us());
    outcome.value.expect("fixture imports").codeplug
}

fn session_for(set: (&str, &str, &[&str])) -> Session {
    Session::new(import_fixture(set), Bandplan::default_us())
}

fn empty_session() -> Session {
    Session::new(Codeplug::default(), Bandplan::default_us())
}

fn edit(json: serde_json::Value) -> Edit {
    serde_json::from_value(json).expect("valid edit JSON")
}

fn id(s: &str) -> Id {
    Id::new(s)
}

/// Applies an edit that must succeed; returns what it created and its diagnostics.
fn ok(session: &mut Session, json: serde_json::Value) -> (Applied, Diagnostics) {
    let outcome = session.apply(&edit(json));
    let applied = outcome
        .value
        .unwrap_or_else(|| panic!("edit failed: {:?}", outcome.diagnostics));
    (applied, outcome.diagnostics)
}

/// Applies an edit that must fail with `code`; the codeplug must be unchanged.
fn fails(session: &mut Session, json: serde_json::Value, code: Code) {
    let before = session.codeplug().clone();
    let can_undo = session.can_undo();
    let outcome = session.apply(&edit(json));
    assert!(outcome.value.is_none(), "edit should have failed");
    assert_eq!(outcome.diagnostics.len(), 1, "{:?}", outcome.diagnostics);
    let d = outcome.diagnostics.iter().next().unwrap();
    assert_eq!(d.code, code, "{d}");
    assert_eq!(d.severity, Severity::Error);
    assert!(!d.message.is_empty());
    assert_eq!(
        session.codeplug(),
        &before,
        "a failed edit changed something"
    );
    assert_eq!(session.can_undo(), can_undo);
}

/// Adds an item and returns its id.
fn add(session: &mut Session, kind: &str, values: serde_json::Value) -> Id {
    let (applied, _) = ok(
        session,
        serde_json::json!({"op": "add", "kind": kind, "values": values}),
    );
    applied.created[0].clone()
}

fn add_channel(session: &mut Session, name: &str, rx: &str) -> Id {
    add(
        session,
        "channel",
        serde_json::json!({"name": name, "rx_frequency": rx}),
    )
}

fn row(session: &Session, kind: ItemKind, item: &Id) -> ViewRow {
    session
        .rows(kind)
        .into_iter()
        .find(|r| &r.id == item)
        .expect("row exists")
}

fn value(session: &Session, kind: ItemKind, item: &Id, field: &str) -> String {
    row(session, kind, item).values[field].clone()
}

fn members(session: &Session, kind: ItemKind, item: &str) -> Vec<String> {
    row(session, kind, &id(item))
        .members
        .unwrap()
        .iter()
        .map(ToString::to_string)
        .collect()
}

fn cell(session: &Session, kind: ItemKind, item: &Id, field: &str) -> String {
    row(session, kind, item).cells[field].clone()
}

fn ids(session: &Session, kind: ItemKind) -> Vec<String> {
    session
        .rows(kind)
        .into_iter()
        .map(|r| r.id.to_string())
        .collect()
}

fn codes(diags: &Diagnostics) -> Vec<Code> {
    diags.iter().map(|d| d.code).collect()
}

/// A session with a few of everything: FM channels, a DMR channel, zones, lists.
fn sample() -> Session {
    let mut s = empty_session();
    add_channel(&mut s, "Simplex", "146.52");
    add(
        &mut s,
        "channel",
        serde_json::json!({"name": "Repeater", "rx_frequency": "146.94", "offset": "-0.6", "rx_tone": "100", "tx_tone": "100.0"}),
    );
    add_channel(&mut s, "Calling", "446.0");
    add(
        &mut s,
        "talkgroup",
        serde_json::json!({"name": "Local", "number": "9"}),
    );
    add(
        &mut s,
        "talkgroup",
        serde_json::json!({"name": "World", "number": "91"}),
    );
    add(
        &mut s,
        "talkgroup_list",
        serde_json::json!({"name": "Main"}),
    );
    add(
        &mut s,
        "radio_id",
        serde_json::json!({"name": "Me", "number": "3120001"}),
    );
    add(&mut s, "scan_list", serde_json::json!({"name": "Scan"}));
    add(&mut s, "zone", serde_json::json!({"name": "Zone A"}));
    add(&mut s, "zone", serde_json::json!({"name": "Zone B"}));
    add(
        &mut s,
        "channel",
        serde_json::json!({"name": "DMR 1", "mode": "dmr", "rx_frequency": "444.0", "talkgroup": "local", "talkgroup_list": "main", "radio_id": "me", "color_code": "3", "timeslot": "2"}),
    );
    ok(
        &mut s,
        serde_json::json!({"op": "add_members", "kind": "zone", "id": "zone-a", "members": ["simplex", "repeater", "calling"]}),
    );
    ok(
        &mut s,
        serde_json::json!({"op": "add_members", "kind": "zone", "id": "zone-b", "members": ["repeater", "dmr-1"]}),
    );
    ok(
        &mut s,
        serde_json::json!({"op": "add_members", "kind": "scan_list", "id": "scan", "members": ["simplex", "repeater"]}),
    );
    ok(
        &mut s,
        serde_json::json!({"op": "add_members", "kind": "talkgroup_list", "id": "main", "members": ["local", "world"]}),
    );
    ok(
        &mut s,
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["repeater"], "field": "scan_list", "value": "scan"}),
    );
    s
}

// --- schema ----------------------------------------------------------------------------------

#[test]
fn field_schema_matches_the_contract() {
    let keys = |kind| -> Vec<&'static str> { edit::fields(kind).iter().map(|f| f.key).collect() };
    assert_eq!(
        keys(ItemKind::Channel),
        [
            "name",
            "mode",
            "rx_frequency",
            "tx_frequency",
            "offset",
            "power",
            "bandwidth",
            "squelch",
            "rx_tone",
            "tx_tone",
            "timeslot",
            "color_code",
            "talkgroup",
            "talkgroup_list",
            "radio_id",
            "rx_only",
            "tx_permit",
            "tx_timeout",
            "scan_list",
            "skip_zone",
            "skip_all",
            "zones"
        ]
    );
    assert_eq!(keys(ItemKind::Zone), ["name", "members"]);
    assert_eq!(keys(ItemKind::ScanList), ["name", "members", "used_by"]);
    assert_eq!(
        keys(ItemKind::TalkgroupList),
        ["name", "members", "used_by"]
    );
    assert_eq!(
        keys(ItemKind::Talkgroup),
        ["name", "number", "call_type", "alert", "used_by"]
    );
    assert_eq!(keys(ItemKind::RadioId), ["name", "number"]);
    assert!(edit::fields(ItemKind::Band).is_empty());

    let json = serde_json::to_value(edit::fields(ItemKind::Channel)).unwrap();
    let rx = &json[2];
    assert_eq!(rx["key"], "rx_frequency");
    assert_eq!(rx["type"], "frequency");
    assert_eq!(rx["label"], "RX MHz");
    assert_eq!(rx["editable"], true);
    assert!(rx.get("options").is_none() && rx.get("modes").is_none());
    let tg = &json[12];
    assert_eq!(tg["type"], "reference");
    assert_eq!(tg["reference"], "talkgroup");
    assert_eq!(tg["modes"], serde_json::json!(["dmr"]));
    let cc = &json[11];
    assert_eq!(
        (cc["min"].as_u64(), cc["max"].as_u64()),
        (Some(0), Some(15))
    );
    assert_eq!(
        json[1]["options"][0],
        serde_json::json!({"value": "fm", "label": "FM"})
    );
    assert_eq!(json[21]["type"], "derived");
    assert_eq!(json[21]["editable"], false);
    // Every enum has options; every derived field is read-only.
    for kind in ALL_KINDS {
        for f in edit::fields(kind) {
            assert_eq!(
                f.field_type == FieldType::Enum,
                !f.options.is_empty(),
                "{}",
                f.key
            );
            assert_eq!(f.field_type == FieldType::Derived, !f.editable, "{}", f.key);
            assert!(!f.help.is_empty() && !f.label.is_empty() && f.width > 0);
        }
    }
}

// --- values round trip on the real fixtures ----------------------------------------------------

/// Setting every editable, applicable field to its own `values` text must change nothing.
#[test]
fn values_round_trip_on_every_fixture_item() {
    for set in FIXTURE_SETS {
        let mut session = session_for(set);
        let before = session.codeplug().clone();
        let mut checked = 0;
        for kind in ALL_KINDS {
            let infos = edit::fields(kind);
            for row in session.rows(kind) {
                assert_eq!(row.cells.len(), infos.len());
                assert_eq!(row.values.len(), infos.len());
                for info in infos.iter().filter(|f| f.editable) {
                    if row.na.contains(&info.key) {
                        assert_eq!(row.cells[info.key], "", "na cells are blank");
                        continue;
                    }
                    let outcome = session.apply(&Edit::Set {
                        kind,
                        ids: vec![row.id.clone()],
                        field: info.key.to_string(),
                        value: row.values[info.key].clone(),
                    });
                    assert!(
                        outcome.value.is_some(),
                        "{}: {kind:?} {} {}: setting {:?} failed: {:?}",
                        set.1,
                        row.id,
                        info.key,
                        row.values[info.key],
                        outcome.diagnostics
                    );
                    assert!(outcome.diagnostics.is_empty(), "{:?}", outcome.diagnostics);
                    checked += 1;
                }
            }
        }
        assert!(checked > 0, "{}", set.1);
        assert_eq!(session.codeplug(), &before, "{} changed", set.1);
        assert!(!session.can_undo(), "no-op edits record no undo steps");
    }
}

#[test]
fn rows_have_members_only_for_lists_and_sensible_cells() {
    let s = sample();
    let simplex = row(&s, ItemKind::Channel, &id("simplex"));
    assert!(simplex.members.is_none());
    assert_eq!(simplex.index, 0);
    assert_eq!(simplex.cells["rx_frequency"], "146.520");
    assert_eq!(simplex.values["rx_frequency"], "146.52");
    assert_eq!(simplex.cells["offset"], "0");
    assert_eq!(simplex.cells["power"], "default");
    assert_eq!(simplex.cells["bandwidth"], "12.5 kHz");
    assert_eq!(simplex.cells["zones"], "Zone A");
    assert_eq!(simplex.cells["rx_only"], "No");
    assert!(simplex.na.contains(&"color_code") && simplex.na.contains(&"talkgroup"));
    assert!(!simplex.na.contains(&"squelch"));
    let repeater = row(&s, ItemKind::Channel, &id("repeater"));
    assert_eq!(repeater.cells["tx_frequency"], "146.340");
    assert_eq!(repeater.values["offset"], "-0.6");
    assert_eq!(repeater.cells["rx_tone"], "100.0");
    assert_eq!(repeater.cells["zones"], "Zone A, Zone B");
    assert_eq!(repeater.cells["scan_list"], "Scan");
    assert_eq!(repeater.values["scan_list"], "scan");
    let dmr = row(&s, ItemKind::Channel, &id("dmr-1"));
    assert_eq!(dmr.cells["talkgroup"], "Local");
    assert_eq!(dmr.values["talkgroup"], "local");
    assert_eq!(dmr.cells["timeslot"], "Slot 2");
    assert_eq!(dmr.values["timeslot"], "2");
    assert!(dmr.na.contains(&"bandwidth") && dmr.na.contains(&"rx_tone"));
    let zone = row(&s, ItemKind::Zone, &id("zone-a"));
    assert_eq!(zone.members.as_deref().unwrap().len(), 3);
    assert_eq!(zone.cells["members"], "3");
    let local = row(&s, ItemKind::Talkgroup, &id("local"));
    // Used by the DMR channel and the talkgroup list.
    assert_eq!(local.cells["used_by"], "2");
    assert_eq!(local.cells["call_type"], "Group");
    let json = serde_json::to_value(&zone).unwrap();
    assert_eq!(json["id"], "zone-a");
    assert_eq!(json["members"][0], "simplex");
    assert!(
        serde_json::to_value(&simplex)
            .unwrap()
            .get("members")
            .is_none()
    );
}

// --- value parsing -----------------------------------------------------------------------------

#[test]
fn parsing_is_lenient_about_spelling() {
    let mut s = sample();
    let set = |s: &mut Session, field: &str, text: &str| {
        ok(
            s,
            serde_json::json!({"op": "set", "kind": "channel", "ids": ["simplex"], "field": field, "value": text}),
        );
        value(s, ItemKind::Channel, &id("simplex"), field)
    };
    assert_eq!(set(&mut s, "rx_frequency", " 146.5200 MHz "), "146.52");
    assert_eq!(set(&mut s, "rx_frequency", "446.00625mhz"), "446.00625");
    assert_eq!(set(&mut s, "tx_frequency", "146"), "146");
    assert_eq!(set(&mut s, "offset", "+0.6 MHz"), "+0.6");
    assert_eq!(set(&mut s, "offset", "-5"), "-5");
    assert_eq!(set(&mut s, "offset", "0"), "0");
    assert_eq!(set(&mut s, "power", "5 W"), "5");
    assert_eq!(set(&mut s, "power", "500 mW"), "0.5");
    assert_eq!(set(&mut s, "power", "2.5w"), "2.5");
    assert_eq!(set(&mut s, "power", "Default"), "default");
    assert_eq!(set(&mut s, "power", "100 W"), "100");
    assert_eq!(set(&mut s, "tx_timeout", "180 s"), "180");
    assert_eq!(set(&mut s, "tx_timeout", "OFF"), "off");
    assert_eq!(set(&mut s, "tx_timeout", ""), "default");
    assert_eq!(set(&mut s, "squelch", "80%"), "80");
    assert_eq!(set(&mut s, "squelch", "default"), "default");
    assert_eq!(set(&mut s, "rx_tone", "100"), "100.0");
    assert_eq!(set(&mut s, "rx_tone", "88.5 Hz"), "88.5");
    assert_eq!(set(&mut s, "rx_tone", "d023n"), "D023N");
    assert_eq!(set(&mut s, "rx_tone", "754I"), "D754I");
    assert_eq!(set(&mut s, "rx_tone", "D023"), "D023N");
    assert_eq!(set(&mut s, "rx_tone", "none"), "");
    assert_eq!(set(&mut s, "bandwidth", "25 kHz"), "25");
    assert_eq!(set(&mut s, "bandwidth", "12.50"), "12.5");
    assert_eq!(set(&mut s, "bandwidth", "20k"), "20");
    assert_eq!(set(&mut s, "tx_permit", "Channel free"), "channel_free");
    assert_eq!(set(&mut s, "tx_permit", "different-tone"), "different_tone");
    assert_eq!(set(&mut s, "rx_only", "Yes"), "true");
    assert_eq!(set(&mut s, "rx_only", "off"), "false");
    assert_eq!(set(&mut s, "skip_zone", "1"), "true");
    assert_eq!(set(&mut s, "name", "  Spaced  name "), "Spaced  name");
    // References: by id, by (unique) name, blank for none.
    ok(
        &mut s,
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["simplex"], "field": "scan_list", "value": "SCAN"}),
    );
    assert_eq!(
        value(&s, ItemKind::Channel, &id("simplex"), "scan_list"),
        "scan"
    );
    assert_eq!(set(&mut s, "scan_list", ""), "");
    // DMR channel fields.
    let set_dmr = |s: &mut Session, field: &str, text: &str| {
        ok(
            s,
            serde_json::json!({"op": "set", "kind": "channel", "ids": ["dmr-1"], "field": field, "value": text}),
        );
        value(s, ItemKind::Channel, &id("dmr-1"), field)
    };
    assert_eq!(set_dmr(&mut s, "timeslot", "TS1"), "1");
    assert_eq!(set_dmr(&mut s, "timeslot", "slot 2"), "2");
    assert_eq!(set_dmr(&mut s, "color_code", "15"), "15");
    assert_eq!(set_dmr(&mut s, "talkgroup", "World"), "world");
}

#[test]
fn bad_values_are_rejected_with_a_message_and_change_nothing() {
    let mut s = sample();
    let bad = [
        ("channel", "rx_frequency", "abc"),
        ("channel", "rx_frequency", ""),
        ("channel", "rx_frequency", "0"),
        ("channel", "rx_frequency", "146.5200001"),
        ("channel", "rx_frequency", "-146"),
        ("channel", "rx_frequency", "999999999999"),
        ("channel", "tx_frequency", "1e6"),
        ("channel", "offset", "abc"),
        ("channel", "offset", ""),
        ("channel", "offset", "+-1"),
        ("channel", "power", "0"),
        ("channel", "power", "lots"),
        ("channel", "power", "-5"),
        ("channel", "power", "500"),
        ("channel", "power", "100.001"),
        ("channel", "power", "100001 mW"),
        ("channel", "tx_timeout", "0"),
        ("channel", "tx_timeout", "soon"),
        ("channel", "squelch", "101"),
        ("channel", "squelch", "loud"),
        ("channel", "rx_tone", "300.5"),
        ("channel", "rx_tone", "10"),
        ("channel", "rx_tone", "D089N"),
        ("channel", "rx_tone", "garbage"),
        ("channel", "mode", "ssb"),
        ("channel", "mode", ""),
        ("channel", "bandwidth", "7"),
        ("channel", "tx_permit", "sometimes"),
        ("channel", "rx_only", "maybe"),
        ("channel", "name", ""),
        ("channel", "name", "   "),
        ("channel", "name", "two\nlines"),
        ("channel", "color_code", "16"),
        ("talkgroup", "number", "0"),
        ("talkgroup", "number", "16777216"),
        ("talkgroup", "number", "-1"),
        ("talkgroup", "number", "abc"),
        ("talkgroup", "call_type", "broadcast"),
        ("radio_id", "number", "1.5"),
    ];
    for (kind, field, text) in bad {
        let target = match kind {
            "channel" => "simplex",
            "talkgroup" => "local",
            _ => "me",
        };
        fails(
            &mut s,
            serde_json::json!({"op": "set", "kind": kind, "ids": [target], "field": field, "value": text}),
            Code::InvalidEdit,
        );
    }
    // The diagnostic points at the field and tells the operator what to type.
    let outcome = s.apply(&edit(serde_json::json!({"op": "set", "kind": "channel", "ids": ["simplex"], "field": "rx_frequency", "value": "abc"})));
    let d = outcome.diagnostics.iter().next().unwrap();
    assert_eq!(d.location.field.as_deref(), Some("rx_frequency"));
    assert!(d.message.contains("abc"));
    assert!(d.help.as_deref().unwrap().contains("146.520"));
}

#[test]
fn unknown_ids_fields_and_kinds_are_errors() {
    let mut s = sample();
    let set = |kind: &str, ids: serde_json::Value, field: &str| serde_json::json!({"op": "set", "kind": kind, "ids": ids, "field": field, "value": "x"});
    fails(
        &mut s,
        set("channel", serde_json::json!(["nope"]), "name"),
        Code::UnknownTarget,
    );
    // One unknown id among known ones fails the whole edit.
    fails(
        &mut s,
        set("channel", serde_json::json!(["simplex", "nope"]), "name"),
        Code::UnknownTarget,
    );
    fails(
        &mut s,
        set("channel", serde_json::json!(["simplex"]), "nope"),
        Code::UnknownTarget,
    );
    // Derived fields are read-only.
    fails(
        &mut s,
        set("channel", serde_json::json!(["simplex"]), "zones"),
        Code::UnknownTarget,
    );
    fails(
        &mut s,
        set("zone", serde_json::json!(["zone-a"]), "members"),
        Code::UnknownTarget,
    );
    fails(
        &mut s,
        set("talkgroup", serde_json::json!(["local"]), "used_by"),
        Code::UnknownTarget,
    );
    // A field of another kind, and bands.
    fails(
        &mut s,
        set("zone", serde_json::json!(["zone-a"]), "rx_frequency"),
        Code::UnknownTarget,
    );
    fails(
        &mut s,
        set("band", serde_json::json!(["x"]), "name"),
        Code::UnknownTarget,
    );
    // Unknown reference targets.
    fails(
        &mut s,
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["dmr-1"], "field": "talkgroup", "value": "nobody"}),
        Code::UnknownTarget,
    );
    // A kind that doesn't exist at all is rejected while reading the edit.
    assert!(
        serde_json::from_value::<Edit>(
            serde_json::json!({"op": "set", "kind": "bogus", "ids": [], "field": "a", "value": "b"})
        )
        .is_err()
    );
    assert!(serde_json::from_value::<Edit>(serde_json::json!({"op": "explode"})).is_err());
}

// --- set ---------------------------------------------------------------------------------------

#[test]
fn set_changes_only_the_target_fields() {
    let mut s = sample();
    let before = s.codeplug().clone();
    ok(
        &mut s,
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["simplex", "calling"], "field": "power", "value": "5"}),
    );
    let after = s.codeplug();
    for (b, a) in before.channels.iter().zip(&after.channels) {
        let mut expected = b.clone();
        if b.name == "Simplex" || b.name == "Calling" {
            expected.power = plungle_core::values::Power::watts(5);
        }
        assert_eq!(&expected, a);
    }
    assert_eq!(before.zones, after.zones);
}

#[test]
fn offset_sets_tx_and_rx_edit_keeps_the_offset() {
    let mut s = sample();
    let repeater = id("repeater");
    ok(
        &mut s,
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["repeater"], "field": "offset", "value": "+5"}),
    );
    assert_eq!(
        value(&s, ItemKind::Channel, &repeater, "tx_frequency"),
        "151.94"
    );
    let (_, diags) = ok(
        &mut s,
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["repeater"], "field": "rx_frequency", "value": "147.0"}),
    );
    assert_eq!(
        value(&s, ItemKind::Channel, &repeater, "tx_frequency"),
        "152",
        "TX moves with RX"
    );
    assert_eq!(value(&s, ItemKind::Channel, &repeater, "offset"), "+5");
    assert_eq!(codes(&diags), [Code::TxMoved]);
    let d = diags.iter().next().unwrap();
    assert_eq!(d.severity, Severity::Warning);
    assert_eq!(d.location.item.as_ref().unwrap().id, "repeater");
    let change = d.change.as_ref().unwrap();
    assert_eq!(
        (change.before.as_str(), change.after.as_str()),
        ("151.94 MHz", "152 MHz")
    );
    // Setting TX directly does not move RX and is not reported.
    let (_, diags) = ok(
        &mut s,
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["repeater"], "field": "tx_frequency", "value": "146.0"}),
    );
    assert!(diags.is_empty());
    assert_eq!(
        value(&s, ItemKind::Channel, &repeater, "rx_frequency"),
        "147"
    );
    // A negative transmit frequency is refused, naming the channel, and nothing changes.
    let before = s.codeplug().clone();
    let outcome = s.apply(&edit(serde_json::json!({"op": "set", "kind": "channel", "ids": ["simplex", "repeater"], "field": "offset", "value": "-200"})));
    assert!(outcome.value.is_none());
    let d = outcome.diagnostics.iter().next().unwrap();
    assert_eq!(d.code, Code::InvalidEdit);
    assert!(d.location.item.is_some());
    assert_eq!(s.codeplug(), &before);
}

#[test]
fn rx_edit_on_many_channels_keeps_each_offset() {
    let mut s = sample();
    // Simplex (0), repeater (-0.6) and calling (0) all move to 146.0.
    let (_, diags) = ok(
        &mut s,
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["simplex", "repeater", "calling"], "field": "rx_frequency", "value": "146.0"}),
    );
    for (name, tx, offset) in [
        ("simplex", "146", "0"),
        ("repeater", "145.4", "-0.6"),
        ("calling", "146", "0"),
    ] {
        let ch = id(name);
        assert_eq!(value(&s, ItemKind::Channel, &ch, "rx_frequency"), "146");
        assert_eq!(value(&s, ItemKind::Channel, &ch, "tx_frequency"), tx);
        assert_eq!(value(&s, ItemKind::Channel, &ch, "offset"), offset);
    }
    // Every channel's TX changed, and each is reported on its own.
    assert_eq!(codes(&diags), [Code::TxMoved; 3]);
    // A channel whose TX does not change (already at the new RX) is not reported.
    let (_, diags) = ok(
        &mut s,
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["simplex"], "field": "rx_frequency", "value": "146.0"}),
    );
    assert!(diags.is_empty());
}

#[test]
fn rx_edit_that_would_give_an_unusable_tx_is_refused() {
    let mut s = sample();
    // A -0.6 offset from 0.5 MHz would transmit at -0.1 MHz.
    fails(
        &mut s,
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["repeater"], "field": "rx_frequency", "value": "0.5"}),
        Code::InvalidEdit,
    );
    // Offset +50000 MHz: moving RX to 60000 MHz would put TX at 110000 MHz, above the limit.
    ok(
        &mut s,
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["calling"], "field": "offset", "value": "+50000"}),
    );
    fails(
        &mut s,
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["simplex", "calling"], "field": "rx_frequency", "value": "60000"}),
        Code::InvalidEdit,
    );
}

#[test]
fn offset_that_gives_zero_or_too_high_tx_is_refused() {
    let mut s = sample();
    // Simplex is 146.52 MHz: an offset of -146.52 would transmit on 0 Hz.
    fails(
        &mut s,
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["simplex"], "field": "offset", "value": "-146.52"}),
        Code::InvalidEdit,
    );
    fails(
        &mut s,
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["simplex"], "field": "offset", "value": "+99999"}),
        Code::InvalidEdit,
    );
}

#[test]
fn set_skips_fields_that_do_not_apply_and_reports_them() {
    let mut s = sample();
    let (_, diags) = ok(
        &mut s,
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["simplex", "dmr-1", "calling"], "field": "color_code", "value": "7"}),
    );
    assert_eq!(
        codes(&diags),
        [Code::FieldNotApplicable, Code::FieldNotApplicable]
    );
    let d = diags.iter().next().unwrap();
    assert_eq!(d.severity, Severity::Warning);
    assert_eq!(d.location.field.as_deref(), Some("color_code"));
    assert_eq!(d.location.item.as_ref().unwrap().id, "simplex");
    assert!(d.help.is_some());
    assert_eq!(
        value(&s, ItemKind::Channel, &id("dmr-1"), "color_code"),
        "7"
    );
    // Squelch applies to FM and AM, not DMR.
    let (_, diags) = ok(
        &mut s,
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["simplex", "dmr-1"], "field": "squelch", "value": "50"}),
    );
    assert_eq!(diags.len(), 1);
    assert_eq!(
        value(&s, ItemKind::Channel, &id("simplex"), "squelch"),
        "50"
    );
    // Nothing applicable: still fine, nothing changed, no undo step for it.
    let steps = s.can_undo();
    let before = s.codeplug().clone();
    let (_, diags) = ok(
        &mut s,
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["simplex"], "field": "talkgroup", "value": ""}),
    );
    assert_eq!(diags.len(), 1);
    assert_eq!(s.codeplug(), &before);
    assert_eq!(s.can_undo(), steps);
}

#[test]
fn mode_change_converts_with_defaults_and_reports_what_was_dropped() {
    let mut s = sample();
    // FM with tones, bandwidth, squelch -> DMR.
    ok(
        &mut s,
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["repeater"], "field": "bandwidth", "value": "25"}),
    );
    ok(
        &mut s,
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["repeater"], "field": "squelch", "value": "40"}),
    );
    let (_, diags) = ok(
        &mut s,
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["repeater"], "field": "mode", "value": "dmr"}),
    );
    assert_eq!(codes(&diags), [Code::ValuesDropped]);
    let d = diags.iter().next().unwrap();
    let change = d.change.as_ref().unwrap();
    for part in [
        "RX tone 100.0",
        "TX tone 100.0",
        "bandwidth 25",
        "squelch 40%",
    ] {
        assert!(
            change.before.contains(part),
            "{} missing {part}",
            change.before
        );
    }
    let r = id("repeater");
    assert_eq!(value(&s, ItemKind::Channel, &r, "mode"), "dmr");
    assert_eq!(value(&s, ItemKind::Channel, &r, "timeslot"), "1");
    assert_eq!(value(&s, ItemKind::Channel, &r, "color_code"), "1");
    // Frequencies, power, and zone membership are untouched.
    assert_eq!(value(&s, ItemKind::Channel, &r, "rx_frequency"), "146.94");
    assert_eq!(cell(&s, ItemKind::Channel, &r, "zones"), "Zone A, Zone B");

    // DMR -> FM drops slot, color code, talkgroup, list, and radio ID with their names.
    let (_, diags) = ok(
        &mut s,
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["dmr-1"], "field": "mode", "value": "fm"}),
    );
    let before = &diags.iter().next().unwrap().change.as_ref().unwrap().before;
    for part in [
        "timeslot 2",
        "color code 3",
        "talkgroup \"Local\"",
        "RX group list \"Main\"",
        "radio ID \"Me\"",
    ] {
        assert!(before.contains(part), "{before} missing {part}");
    }
    assert_eq!(
        value(&s, ItemKind::Channel, &id("dmr-1"), "bandwidth"),
        "12.5"
    );
    // Same mode: nothing happens.
    let (_, diags) = ok(
        &mut s,
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["dmr-1"], "field": "mode", "value": "fm"}),
    );
    assert!(diags.is_empty());
    // FM <-> AM keeps the squelch.
    ok(
        &mut s,
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["simplex"], "field": "squelch", "value": "30"}),
    );
    let (_, diags) = ok(
        &mut s,
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["simplex"], "field": "mode", "value": "AM"}),
    );
    assert!(diags.is_empty(), "{diags:?}");
    assert_eq!(
        value(&s, ItemKind::Channel, &id("simplex"), "squelch"),
        "30"
    );
    // Undo brings everything back.
    assert!(s.undo());
    assert!(s.undo());
    assert!(s.undo());
    assert_eq!(
        value(&s, ItemKind::Channel, &id("dmr-1"), "color_code"),
        "3"
    );
}

#[test]
fn mode_change_clears_extras_and_reports_them() {
    let mut s = session_for(FIXTURE_SETS[1]);
    let first = s
        .codeplug()
        .channels
        .iter()
        .find(|c| !c.extras.is_empty())
        .expect("Anytone channels have extras")
        .clone();
    let to = if matches!(first.mode, Mode::Fm(_)) {
        "am"
    } else {
        "fm"
    };
    let (_, diags) = ok(
        &mut s,
        serde_json::json!({"op": "set", "kind": "channel", "ids": [first.id.as_str()], "field": "mode", "value": to}),
    );
    assert!(codes(&diags).contains(&Code::ExtrasCleared));
    let d = diags
        .iter()
        .find(|d| d.code == Code::ExtrasCleared)
        .unwrap();
    assert!(d.change.is_some());
    assert!(s.codeplug().channel(&first.id).unwrap().extras.is_empty());
    assert!(s.undo());
    assert_eq!(s.codeplug().channel(&first.id).unwrap(), &first);
}

// --- add ---------------------------------------------------------------------------------------

#[test]
fn add_applies_defaults() {
    let mut s = empty_session();
    let ch = add_channel(&mut s, "Local 2m", "146.52");
    assert_eq!(ch.as_str(), "local-2m");
    let c = s.codeplug().channel(&ch).unwrap();
    assert_eq!(c.tx_frequency, c.rx_frequency, "TX defaults to RX");
    assert_eq!(c.tx_timeout, Timeout::Default);
    assert_eq!(value(&s, ItemKind::Channel, &ch, "bandwidth"), "12.5");
    assert_eq!(value(&s, ItemKind::Channel, &ch, "power"), "default");
    assert_eq!(value(&s, ItemKind::Channel, &ch, "mode"), "fm");
    // A repeater with an offset.
    let rep = add(
        &mut s,
        "channel",
        serde_json::json!({"name": "Rep", "rx_frequency": "146.94", "offset": "-0.6", "power": "5"}),
    );
    assert_eq!(value(&s, ItemKind::Channel, &rep, "tx_frequency"), "146.34");
    // DMR defaults.
    let dmr = add(
        &mut s,
        "channel",
        serde_json::json!({"name": "DMR", "mode": "dmr", "rx_frequency": "444"}),
    );
    assert_eq!(value(&s, ItemKind::Channel, &dmr, "timeslot"), "1");
    assert_eq!(value(&s, ItemKind::Channel, &dmr, "color_code"), "1");
    // Same name gets a unique id; position.
    let again = add(
        &mut s,
        "channel",
        serde_json::json!({"name": "Local 2m", "rx_frequency": "146.55"}),
    );
    assert_eq!(again.as_str(), "local-2m-2");
    let (applied, _) = ok(
        &mut s,
        serde_json::json!({"op": "add", "kind": "channel", "at": 0, "values": {"name": "First", "rx_frequency": "146.4"}}),
    );
    assert_eq!(ids(&s, ItemKind::Channel)[0], applied.created[0].as_str());
    // Fields that do not apply are reported, not silently dropped.
    let (_, diags) = ok(
        &mut s,
        serde_json::json!({"op": "add", "kind": "channel", "values": {"name": "FM", "rx_frequency": "146.4", "color_code": "3"}}),
    );
    assert_eq!(codes(&diags), [Code::FieldNotApplicable]);
    // Other kinds.
    let tg = add(
        &mut s,
        "talkgroup",
        serde_json::json!({"name": "TAC 310", "number": "310", "call_type": "private", "alert": "yes"}),
    );
    assert_eq!(value(&s, ItemKind::Talkgroup, &tg, "call_type"), "private");
    assert_eq!(value(&s, ItemKind::Talkgroup, &tg, "alert"), "true");
    let zone = add(&mut s, "zone", serde_json::json!({"name": "Z"}));
    assert_eq!(row(&s, ItemKind::Zone, &zone).members.unwrap().len(), 0);
}

#[test]
fn add_rejects_missing_or_bad_values_and_positions() {
    let mut s = sample();
    let add_edit = |kind: &str, values: serde_json::Value| serde_json::json!({"op": "add", "kind": kind, "values": values});
    fails(
        &mut s,
        add_edit("channel", serde_json::json!({"rx_frequency": "146.52"})),
        Code::InvalidEdit,
    );
    fails(
        &mut s,
        add_edit("channel", serde_json::json!({"name": "X"})),
        Code::InvalidEdit,
    );
    fails(
        &mut s,
        add_edit(
            "channel",
            serde_json::json!({"name": " ", "rx_frequency": "146.52"}),
        ),
        Code::InvalidEdit,
    );
    fails(
        &mut s,
        add_edit(
            "channel",
            serde_json::json!({"name": "X", "rx_frequency": "abc"}),
        ),
        Code::InvalidEdit,
    );
    fails(
        &mut s,
        add_edit(
            "channel",
            serde_json::json!({"name": "X", "rx_frequency": "146.5", "nope": "1"}),
        ),
        Code::UnknownTarget,
    );
    fails(
        &mut s,
        add_edit(
            "channel",
            serde_json::json!({"name": "X", "rx_frequency": "146.5", "zones": "A"}),
        ),
        Code::UnknownTarget,
    );
    fails(
        &mut s,
        add_edit(
            "channel",
            serde_json::json!({"name": "X", "rx_frequency": "146.5", "talkgroup": "nobody", "mode": "dmr"}),
        ),
        Code::UnknownTarget,
    );
    fails(
        &mut s,
        add_edit("talkgroup", serde_json::json!({"name": "X"})),
        Code::InvalidEdit,
    );
    fails(
        &mut s,
        add_edit("radio_id", serde_json::json!({"number": "5"})),
        Code::InvalidEdit,
    );
    fails(
        &mut s,
        add_edit("zone", serde_json::json!({})),
        Code::InvalidEdit,
    );
    fails(
        &mut s,
        add_edit("band", serde_json::json!({"name": "X"})),
        Code::UnknownTarget,
    );
    fails(
        &mut s,
        serde_json::json!({"op": "add", "kind": "zone", "at": 99, "values": {"name": "X"}}),
        Code::InvalidEdit,
    );
    // `at` equal to the length is the end.
    let n = s.codeplug().zones.len();
    ok(
        &mut s,
        serde_json::json!({"op": "add", "kind": "zone", "at": n, "values": {"name": "Last"}}),
    );
    assert_eq!(s.codeplug().zones.last().unwrap().name, "Last");
}

// --- duplicate ---------------------------------------------------------------------------------

#[test]
fn duplicate_inserts_after_originals_with_unique_names() {
    let mut s = sample();
    let (applied, diags) = ok(
        &mut s,
        serde_json::json!({"op": "duplicate", "kind": "channel", "ids": ["calling", "simplex"], "with_membership": false}),
    );
    assert!(diags.is_empty());
    assert_eq!(applied.created.len(), 2);
    assert_eq!(
        ids(&s, ItemKind::Channel),
        [
            "simplex",
            "simplex-2",
            "repeater",
            "calling",
            "calling-2",
            "dmr-1"
        ]
    );
    let names: Vec<String> = s
        .codeplug()
        .channels
        .iter()
        .map(|c| c.name.clone())
        .collect();
    assert_eq!(
        names,
        [
            "Simplex",
            "Simplex 2",
            "Repeater",
            "Calling",
            "Calling 2",
            "DMR 1"
        ]
    );
    // Copies are not in zones unless asked.
    assert_eq!(cell(&s, ItemKind::Channel, &id("simplex-2"), "zones"), "");
    // A second duplicate picks the next free number.
    ok(
        &mut s,
        serde_json::json!({"op": "duplicate", "kind": "channel", "ids": ["simplex"]}),
    );
    assert!(s.codeplug().channels.iter().any(|c| c.name == "Simplex 3"));
    // Settings are copied, ids differ; provenance is dropped, extras kept.
    let (a, b) = (
        s.codeplug().channel(&id("repeater")).unwrap(),
        s.codeplug().channel(&id("dmr-1")).unwrap(),
    );
    assert_ne!(a.id, b.id);
}

#[test]
fn duplicate_keeps_extras_and_drops_provenance() {
    let mut s = session_for(FIXTURE_SETS[1]);
    let first = s
        .codeplug()
        .channels
        .iter()
        .find(|c| c.provenance.is_some() && !c.extras.is_empty())
        .expect("an imported channel with extras")
        .clone();
    let position = s
        .codeplug()
        .channels
        .iter()
        .position(|c| c.id == first.id)
        .unwrap();
    let (applied, _) = ok(
        &mut s,
        serde_json::json!({"op": "duplicate", "kind": "channel", "ids": [first.id.as_str()]}),
    );
    let copy = s.codeplug().channel(&applied.created[0]).unwrap();
    assert!(copy.provenance.is_none());
    assert_eq!(copy.extras, first.extras);
    assert_eq!(copy.rx_frequency, first.rx_frequency);
    assert_eq!(
        s.codeplug().channels[position + 1].id,
        copy.id,
        "inserted right after the original"
    );
}

#[test]
fn duplicate_with_membership_joins_the_same_lists_right_after() {
    let mut s = sample();
    ok(
        &mut s,
        serde_json::json!({"op": "duplicate", "kind": "channel", "ids": ["repeater"], "with_membership": true}),
    );
    assert_eq!(
        members(&s, ItemKind::Zone, "zone-a"),
        ["simplex", "repeater", "repeater-2", "calling"]
    );
    assert_eq!(
        members(&s, ItemKind::Zone, "zone-b"),
        ["repeater", "repeater-2", "dmr-1"]
    );
    assert_eq!(
        members(&s, ItemKind::ScanList, "scan"),
        ["simplex", "repeater", "repeater-2"]
    );
    ok(
        &mut s,
        serde_json::json!({"op": "duplicate", "kind": "talkgroup", "ids": ["local"], "with_membership": true}),
    );
    assert_eq!(
        members(&s, ItemKind::TalkgroupList, "main"),
        ["local", "local-2", "world"]
    );
    // Duplicating a zone copies its members; unknown ids fail.
    ok(
        &mut s,
        serde_json::json!({"op": "duplicate", "kind": "zone", "ids": ["zone-b"]}),
    );
    assert_eq!(
        members(&s, ItemKind::Zone, "zone-b-2"),
        members(&s, ItemKind::Zone, "zone-b")
    );
    fails(
        &mut s,
        serde_json::json!({"op": "duplicate", "kind": "channel", "ids": ["nope"]}),
        Code::UnknownTarget,
    );
}

// --- delete ------------------------------------------------------------------------------------

fn assert_no_dangling(cp: &Codeplug) {
    let channels: HashSet<_> = cp.channels.iter().map(|c| &c.id).collect();
    let talkgroups: HashSet<_> = cp.talkgroups.iter().map(|c| &c.id).collect();
    let lists: HashSet<_> = cp.talkgroup_lists.iter().map(|c| &c.id).collect();
    let scans: HashSet<_> = cp.scan_lists.iter().map(|c| &c.id).collect();
    let radios: HashSet<_> = cp.radio_ids.iter().map(|c| &c.id).collect();
    for z in &cp.zones {
        assert!(
            z.channels.iter().all(|c| channels.contains(c)),
            "zone {}",
            z.id
        );
    }
    for z in &cp.scan_lists {
        assert!(
            z.channels.iter().all(|c| channels.contains(c)),
            "scan list {}",
            z.id
        );
    }
    for l in &cp.talkgroup_lists {
        assert!(
            l.talkgroups.iter().all(|t| talkgroups.contains(t)),
            "list {}",
            l.id
        );
    }
    for c in &cp.channels {
        assert!(
            c.scan.scan_list.iter().all(|s| scans.contains(s)),
            "channel {} scan list",
            c.id
        );
        if let Mode::Dmr(d) = &c.mode {
            assert!(
                d.talkgroup.iter().all(|t| talkgroups.contains(t)),
                "channel {} talkgroup",
                c.id
            );
            assert!(
                d.talkgroup_list.iter().all(|t| lists.contains(t)),
                "channel {} list",
                c.id
            );
            assert!(
                d.radio_id.iter().all(|t| radios.contains(t)),
                "channel {} radio id",
                c.id
            );
        }
    }
    for kind in ALL_KINDS {
        let rows = ids_of(cp, kind);
        let unique: HashSet<_> = rows.iter().collect();
        assert_eq!(unique.len(), rows.len(), "duplicate ids in {kind:?}");
    }
}

fn ids_of(cp: &Codeplug, kind: ItemKind) -> Vec<String> {
    let s = Session::new(cp.clone(), Bandplan::default_us());
    ids(&s, kind)
}

#[test]
fn delete_channel_removes_it_from_lists_and_reports() {
    let mut s = sample();
    let (_, diags) = ok(
        &mut s,
        serde_json::json!({"op": "delete", "kind": "channel", "ids": ["repeater", "calling"]}),
    );
    assert_eq!(ids(&s, ItemKind::Channel), ["simplex", "dmr-1"]);
    assert_no_dangling(s.codeplug());
    // One notice per affected list: zone A, zone B, the scan list.
    assert_eq!(codes(&diags), [Code::ReferencesRemoved; 3]);
    let zone_a = diags
        .iter()
        .find(|d| d.location.item.as_ref().is_some_and(|i| i.id == "zone-a"))
        .unwrap();
    assert!(zone_a.message.contains("\"Repeater\"") && zone_a.message.contains("\"Calling\""));
    assert_eq!(zone_a.severity, Severity::Warning);
    assert_eq!(zone_a.change.as_ref().unwrap().before, "3 members");
    assert_eq!(zone_a.change.as_ref().unwrap().after, "1 members");
    // Undo restores both the items and their memberships.
    assert!(s.undo());
    assert_eq!(
        row(&s, ItemKind::Zone, &id("zone-a"))
            .members
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        value(&s, ItemKind::Channel, &id("repeater"), "scan_list"),
        "scan"
    );
}

#[test]
fn delete_clears_references_from_channels_and_lists() {
    let mut s = sample();
    let (_, diags) = ok(
        &mut s,
        serde_json::json!({"op": "delete", "kind": "talkgroup", "ids": ["local"]}),
    );
    assert_no_dangling(s.codeplug());
    assert_eq!(value(&s, ItemKind::Channel, &id("dmr-1"), "talkgroup"), "");
    assert_eq!(
        row(&s, ItemKind::TalkgroupList, &id("main"))
            .members
            .unwrap()
            .len(),
        1
    );
    assert_eq!(codes(&diags), [Code::ReferencesRemoved; 2]);
    assert!(diags.iter().any(|d| d.message.contains("DMR 1")));

    let (_, diags) = ok(
        &mut s,
        serde_json::json!({"op": "delete", "kind": "talkgroup_list", "ids": ["main"]}),
    );
    assert_eq!(
        value(&s, ItemKind::Channel, &id("dmr-1"), "talkgroup_list"),
        ""
    );
    assert_eq!(codes(&diags), [Code::ReferencesRemoved]);
    let (_, diags) = ok(
        &mut s,
        serde_json::json!({"op": "delete", "kind": "radio_id", "ids": ["me"]}),
    );
    assert_eq!(value(&s, ItemKind::Channel, &id("dmr-1"), "radio_id"), "");
    assert_eq!(codes(&diags), [Code::ReferencesRemoved]);
    let (_, diags) = ok(
        &mut s,
        serde_json::json!({"op": "delete", "kind": "scan_list", "ids": ["scan"]}),
    );
    assert_eq!(
        value(&s, ItemKind::Channel, &id("repeater"), "scan_list"),
        ""
    );
    assert_eq!(codes(&diags), [Code::ReferencesRemoved]);
    assert_no_dangling(s.codeplug());
    // A zone is referred to by nobody; deleting it reports nothing.
    let (_, diags) = ok(
        &mut s,
        serde_json::json!({"op": "delete", "kind": "zone", "ids": ["zone-a"]}),
    );
    assert!(diags.is_empty());
    // Deleting something nobody uses reports nothing; an empty id list is a no-op.
    let (_, diags) = ok(
        &mut s,
        serde_json::json!({"op": "delete", "kind": "channel", "ids": []}),
    );
    assert!(diags.is_empty());
    fails(
        &mut s,
        serde_json::json!({"op": "delete", "kind": "channel", "ids": ["simplex", "nope"]}),
        Code::UnknownTarget,
    );
}

// --- move, reorder, members --------------------------------------------------------------------

#[test]
fn move_keeps_block_order_and_clamps() {
    let mut s = sample();
    let order = |s: &Session| ids(s, ItemKind::Channel);
    assert_eq!(order(&s), ["simplex", "repeater", "calling", "dmr-1"]);
    ok(
        &mut s,
        serde_json::json!({"op": "move", "kind": "channel", "ids": ["dmr-1", "repeater"], "to": 0}),
    );
    assert_eq!(
        order(&s),
        ["repeater", "dmr-1", "simplex", "calling"],
        "block keeps relative order"
    );
    ok(
        &mut s,
        serde_json::json!({"op": "move", "kind": "channel", "ids": ["repeater"], "to": 2}),
    );
    assert_eq!(order(&s), ["dmr-1", "simplex", "repeater", "calling"]);
    ok(
        &mut s,
        serde_json::json!({"op": "move", "kind": "channel", "ids": ["dmr-1", "simplex"], "to": 999}),
    );
    assert_eq!(
        order(&s),
        ["repeater", "calling", "dmr-1", "simplex"],
        "clamped to the end"
    );
    // Moving to where it already is changes nothing.
    ok(
        &mut s,
        serde_json::json!({"op": "move", "kind": "channel", "ids": ["repeater"], "to": 0}),
    );
    assert_eq!(order(&s)[0], "repeater");
    fails(
        &mut s,
        serde_json::json!({"op": "move", "kind": "channel", "ids": ["nope"], "to": 0}),
        Code::UnknownTarget,
    );
}

#[test]
fn reorder_requires_a_permutation() {
    let mut s = sample();
    ok(
        &mut s,
        serde_json::json!({"op": "reorder", "kind": "channel", "order": ["dmr-1", "calling", "repeater", "simplex"]}),
    );
    assert_eq!(
        ids(&s, ItemKind::Channel),
        ["dmr-1", "calling", "repeater", "simplex"]
    );
    let reorder = |order: serde_json::Value| serde_json::json!({"op": "reorder", "kind": "channel", "order": order});
    fails(
        &mut s,
        reorder(serde_json::json!(["dmr-1", "calling", "repeater"])),
        Code::InvalidEdit,
    );
    fails(
        &mut s,
        reorder(serde_json::json!([
            "dmr-1", "calling", "repeater", "simplex", "x"
        ])),
        Code::InvalidEdit,
    );
    fails(
        &mut s,
        reorder(serde_json::json!(["dmr-1", "dmr-1", "repeater", "simplex"])),
        Code::InvalidEdit,
    );
    fails(
        &mut s,
        reorder(serde_json::json!(["dmr-1", "calling", "repeater", "nope"])),
        Code::UnknownTarget,
    );
    // Reorder through sorted_ids is the "make this the order" path.
    let sorted = s.sorted_ids(ItemKind::Channel, "name", false);
    let order: Vec<String> = sorted.iter().map(ToString::to_string).collect();
    ok(&mut s, reorder(serde_json::json!(order)));
    assert_eq!(
        ids(&s, ItemKind::Channel),
        ["calling", "dmr-1", "repeater", "simplex"]
    );
}

#[test]
fn members_set_add_and_validate() {
    let mut s = sample();
    ok(
        &mut s,
        serde_json::json!({"op": "set_members", "kind": "zone", "id": "zone-a", "members": ["calling", "simplex"]}),
    );
    assert_eq!(
        members(&s, ItemKind::Zone, "zone-a"),
        ["calling", "simplex"]
    );
    let (_, diags) = ok(
        &mut s,
        serde_json::json!({"op": "add_members", "kind": "zone", "id": "zone-a", "members": ["simplex", "repeater", "repeater"]}),
    );
    assert_eq!(codes(&diags), [Code::AlreadyMember]);
    assert_eq!(diags.iter().next().unwrap().severity, Severity::Info);
    assert_eq!(
        members(&s, ItemKind::Zone, "zone-a"),
        ["calling", "simplex", "repeater"]
    );
    let (_, diags) = ok(
        &mut s,
        serde_json::json!({"op": "set_members", "kind": "scan_list", "id": "scan", "members": ["calling", "calling"]}),
    );
    assert_eq!(codes(&diags), [Code::AlreadyMember]);
    assert_eq!(members(&s, ItemKind::ScanList, "scan"), ["calling"]);
    ok(
        &mut s,
        serde_json::json!({"op": "set_members", "kind": "talkgroup_list", "id": "main", "members": []}),
    );
    ok(
        &mut s,
        serde_json::json!({"op": "add_members", "kind": "talkgroup_list", "id": "main", "members": ["world"]}),
    );
    assert_eq!(members(&s, ItemKind::TalkgroupList, "main"), ["world"]);
    // Errors.
    fails(
        &mut s,
        serde_json::json!({"op": "set_members", "kind": "zone", "id": "nope", "members": []}),
        Code::UnknownTarget,
    );
    fails(
        &mut s,
        serde_json::json!({"op": "set_members", "kind": "zone", "id": "zone-a", "members": ["nope"]}),
        Code::UnknownTarget,
    );
    fails(
        &mut s,
        serde_json::json!({"op": "add_members", "kind": "zone", "id": "zone-a", "members": ["local"]}),
        Code::UnknownTarget,
    );
    fails(
        &mut s,
        serde_json::json!({"op": "add_members", "kind": "talkgroup_list", "id": "main", "members": ["simplex"]}),
        Code::UnknownTarget,
    );
    fails(
        &mut s,
        serde_json::json!({"op": "add_members", "kind": "channel", "id": "simplex", "members": []}),
        Code::InvalidEdit,
    );
}

// --- add with members, batch -------------------------------------------------------------------

#[test]
fn add_with_members_creates_a_populated_list_in_one_step() {
    let mut s = sample();
    let before = s.codeplug().clone();
    let (applied, diags) = ok(
        &mut s,
        serde_json::json!({"op": "add", "kind": "zone", "values": {"name": "New"}, "members": ["calling", "simplex"]}),
    );
    assert!(diags.is_empty());
    assert_eq!(applied.created, [id("new")]);
    assert_eq!(members(&s, ItemKind::Zone, "new"), ["calling", "simplex"]);
    ok(
        &mut s,
        serde_json::json!({"op": "add", "kind": "talkgroup_list", "values": {"name": "TGs"}, "members": ["world"]}),
    );
    ok(
        &mut s,
        serde_json::json!({"op": "add", "kind": "scan_list", "values": {"name": "Scan 2"}, "members": ["calling", "calling"]}),
    );
    assert_eq!(members(&s, ItemKind::ScanList, "scan-2"), ["calling"]);
    // Three adds, three undo steps (not six).
    assert!(s.undo() && s.undo() && s.undo());
    assert_eq!(s.codeplug(), &before);
    // Members are checked like add_members; nothing is added on error.
    fails(
        &mut s,
        serde_json::json!({"op": "add", "kind": "zone", "values": {"name": "Bad"}, "members": ["nope"]}),
        Code::UnknownTarget,
    );
    fails(
        &mut s,
        serde_json::json!({"op": "add", "kind": "zone", "values": {"name": "Bad"}, "members": ["local"]}),
        Code::UnknownTarget,
    );
    fails(
        &mut s,
        serde_json::json!({"op": "add", "kind": "channel", "values": {"name": "Bad", "rx_frequency": "146.5"}, "members": ["simplex"]}),
        Code::InvalidEdit,
    );
}

#[test]
fn batch_is_one_atomic_undo_step() {
    let mut s = sample();
    let before = s.codeplug().clone();
    let (applied, diags) = ok(
        &mut s,
        serde_json::json!({"op": "batch", "edits": [
            {"op": "set", "kind": "channel", "ids": ["simplex", "calling"], "field": "power", "value": "5"},
            {"op": "set", "kind": "channel", "ids": ["dmr-1", "simplex"], "field": "color_code", "value": "5"},
            {"op": "add", "kind": "zone", "values": {"name": "One"}, "members": ["simplex"]},
            {"op": "add", "kind": "zone", "values": {"name": "Two"}},
        ]}),
    );
    // Both edits' diagnostics (color code does not apply to the FM channel) and created ids.
    assert_eq!(codes(&diags), [Code::FieldNotApplicable]);
    assert_eq!(applied.created, [id("one"), id("two")]);
    assert_eq!(value(&s, ItemKind::Channel, &id("calling"), "power"), "5");
    assert_eq!(
        value(&s, ItemKind::Channel, &id("dmr-1"), "color_code"),
        "5"
    );
    assert_eq!(members(&s, ItemKind::Zone, "one"), ["simplex"]);
    let after = s.codeplug().clone();
    assert!(s.undo());
    assert_eq!(s.codeplug(), &before);
    assert!(s.redo());
    assert_eq!(s.codeplug(), &after);
    // Each of the four edits was not its own step: one undo got all the way back.
    assert!(s.undo());
    assert_eq!(s.codeplug(), &before);
}

#[test]
fn batch_failure_applies_nothing_and_batches_cannot_nest() {
    let mut s = sample();
    fails(
        &mut s,
        serde_json::json!({"op": "batch", "edits": [
            {"op": "set", "kind": "channel", "ids": ["simplex"], "field": "power", "value": "5"},
            {"op": "set", "kind": "channel", "ids": ["calling"], "field": "rx_frequency", "value": "banana"},
        ]}),
        Code::InvalidEdit,
    );
    fails(
        &mut s,
        serde_json::json!({"op": "batch", "edits": [
            {"op": "add", "kind": "zone", "values": {"name": "X"}},
            {"op": "set", "kind": "channel", "ids": ["nope"], "field": "power", "value": "5"},
        ]}),
        Code::UnknownTarget,
    );
    fails(
        &mut s,
        serde_json::json!({"op": "batch", "edits": [{"op": "batch", "edits": []}]}),
        Code::InvalidEdit,
    );
    // An empty batch changes nothing and records no step (the redo stack survives).
    assert!(s.undo());
    let (applied, _) = ok(&mut s, serde_json::json!({"op": "batch", "edits": []}));
    assert!(applied.created.is_empty());
    assert!(s.can_redo());
}

// --- find and replace in names -----------------------------------------------------------------

fn names(session: &Session, kind: ItemKind) -> Vec<String> {
    session
        .rows(kind)
        .into_iter()
        .map(|r| r.cells["name"].clone())
        .collect()
}

fn replace(
    kind: &str,
    ids: &[&str],
    find: &str,
    with: &str,
    match_case: bool,
) -> serde_json::Value {
    serde_json::json!({"op": "replace_in_names", "kind": kind, "ids": ids,
        "find": find, "replace": with, "match_case": match_case})
}

/// Three channels, "Local 1", "local 2", and "Wide".
fn session_with_names() -> (Session, Vec<Id>) {
    let mut s = empty_session();
    let ids = vec![
        add_channel(&mut s, "Local 1", "146.52"),
        add_channel(&mut s, "local 2", "146.54"),
        add_channel(&mut s, "Wide", "146.56"),
    ];
    (s, ids)
}

/// How many steps can be undone (consumes the session).
fn undo_steps(mut s: Session) -> usize {
    let mut n = 0;
    while s.undo() {
        n += 1;
    }
    n
}

#[test]
fn replace_in_names_replaces_every_occurrence_and_reports_each_renamed_item() {
    let (mut s, ids) = session_with_names();
    let all: Vec<&str> = ids.iter().map(Id::as_str).collect();
    let (applied, diags) = ok(&mut s, replace("channel", &all, "l", "L-", false));
    assert!(applied.created.is_empty());
    // Both letters in "Local 1" ("L" and the "l" at the end), and in "local 2" too.
    assert_eq!(
        names(&s, ItemKind::Channel),
        vec!["L-ocaL- 1", "L-ocaL- 2", "Wide"]
    );
    // Only the renamed items are reported ("Wide" has no "l"), each with before and after.
    assert_eq!(diags.len(), 2);
    for (d, (before, after)) in diags
        .iter()
        .zip([("Local 1", "L-ocaL- 1"), ("local 2", "L-ocaL- 2")])
    {
        assert_eq!(d.code, Code::Renamed);
        assert_eq!(d.code.id(), "E0009");
        assert_eq!(d.severity, Severity::Info);
        let change = d.change.as_ref().unwrap();
        assert_eq!(
            (change.before.as_str(), change.after.as_str()),
            (before, after)
        );
        let item = d.location.item.as_ref().unwrap();
        assert_eq!((item.kind, item.name.as_str()), (ItemKind::Channel, after));
        assert_eq!(d.location.field.as_deref(), Some("name"));
    }
    // Ids and everything else are unchanged.
    assert_eq!(s.codeplug().channels[0].id, ids[0]);
}

#[test]
fn replace_in_names_can_match_case() {
    let (mut s, ids) = session_with_names();
    let all: Vec<&str> = ids.iter().map(Id::as_str).collect();
    let (_, diags) = ok(&mut s, replace("channel", &all, "Local", "Near", true));
    assert_eq!(
        names(&s, ItemKind::Channel),
        vec!["Near 1", "local 2", "Wide"]
    );
    assert_eq!(diags.len(), 1);
    // Without match_case (the default when left out) it finds both.
    let outcome = s.apply(&edit(
        serde_json::json!({"op": "replace_in_names", "kind": "channel",
        "ids": all, "find": "NEAR", "replace": "Far"}),
    ));
    assert_eq!(outcome.diagnostics.len(), 1);
    assert_eq!(
        names(&s, ItemKind::Channel),
        vec!["Far 1", "local 2", "Wide"]
    );
}

#[test]
fn replace_in_names_is_plain_text_and_ignores_case_letter_by_letter() {
    let mut s = empty_session();
    let a = add_channel(&mut s, "A.B (x) *", "146.52");
    let b = add_channel(&mut s, "ÉCOLE école", "146.54");
    ok(&mut s, replace("channel", &[a.as_str()], ".", "-", false));
    ok(
        &mut s,
        replace("channel", &[a.as_str()], "(x) *", "[y]", false),
    );
    // Not regular expressions or wildcards.
    assert_eq!(names(&s, ItemKind::Channel)[0], "A-B [y]");
    ok(
        &mut s,
        replace("channel", &[b.as_str()], "école", "Ecole", false),
    );
    assert_eq!(names(&s, ItemKind::Channel)[1], "Ecole Ecole");
    // Replacements may be longer or shorter, and empty (deleting the text).
    ok(
        &mut s,
        replace("channel", &[b.as_str()], "Ecole ", "", true),
    );
    assert_eq!(names(&s, ItemKind::Channel)[1], "Ecole");
}

#[test]
fn replace_in_names_changes_only_the_given_ids_and_works_for_every_kind() {
    let (mut s, ids) = session_with_names();
    ok(
        &mut s,
        replace("channel", &[ids[0].as_str()], "o", "0", false),
    );
    assert_eq!(
        names(&s, ItemKind::Channel),
        vec!["L0cal 1", "local 2", "Wide"]
    );

    let zone = add(&mut s, "zone", serde_json::json!({"name": "North zone"}));
    let list = add(
        &mut s,
        "talkgroup_list",
        serde_json::json!({"name": "North list"}),
    );
    let scan = add(
        &mut s,
        "scan_list",
        serde_json::json!({"name": "North scan"}),
    );
    let tg = add(
        &mut s,
        "talkgroup",
        serde_json::json!({"name": "North TG", "number": "1"}),
    );
    let rid = add(
        &mut s,
        "radio_id",
        serde_json::json!({"name": "North ID", "number": "5"}),
    );
    for (kind, item) in [
        ("zone", zone),
        ("talkgroup_list", list),
        ("scan_list", scan),
        ("talkgroup", tg),
        ("radio_id", rid),
    ] {
        ok(
            &mut s,
            replace(kind, &[item.as_str()], "North", "South", true),
        );
    }
    assert_eq!(names(&s, ItemKind::Zone), vec!["South zone"]);
    assert_eq!(names(&s, ItemKind::TalkgroupList), vec!["South list"]);
    assert_eq!(names(&s, ItemKind::ScanList), vec!["South scan"]);
    assert_eq!(names(&s, ItemKind::Talkgroup), vec!["South TG"]);
    assert_eq!(names(&s, ItemKind::RadioId), vec!["South ID"]);
}

#[test]
fn replace_in_names_is_one_undo_step() {
    let (mut s, ids) = session_with_names();
    let all: Vec<&str> = ids.iter().map(Id::as_str).collect();
    let before = s.codeplug().clone();
    ok(&mut s, replace("channel", &all, "l", "L", false));
    assert_ne!(s.codeplug(), &before);
    assert!(s.undo());
    assert_eq!(s.codeplug(), &before);
    assert!(s.redo());
    assert_eq!(
        names(&s, ItemKind::Channel),
        vec!["LocaL 1", "LocaL 2", "Wide"]
    );
    // As part of a batch it is atomic with the other edits.
    let (mut s, ids) = session_with_names();
    let before = s.codeplug().clone();
    let batch = serde_json::json!({"op": "batch", "edits": [
        replace("channel", &[ids[0].as_str()], "Local", "Near", true),
        {"op": "set", "kind": "channel", "ids": [ids[2].as_str()], "field": "name", "value": "Far"}]});
    ok(&mut s, batch);
    assert_eq!(
        names(&s, ItemKind::Channel),
        vec!["Near 1", "local 2", "Far"]
    );
    assert!(s.undo());
    assert_eq!(s.codeplug(), &before);
}

#[test]
fn replace_in_names_refuses_everything_if_any_name_would_be_empty() {
    let (mut s, ids) = session_with_names();
    let all: Vec<&str> = ids.iter().map(Id::as_str).collect();
    // "Wide" would become empty; "Local 1" would be renamed first, but nothing may change.
    fails(
        &mut s,
        replace("channel", &all, "Wide", "", true),
        Code::InvalidEdit,
    );
    let mut s2 = empty_session();
    let a = add_channel(&mut s2, "Local 1", "146.52");
    let b = add_channel(&mut s2, "Wide", "146.56");
    fails(
        &mut s2,
        replace("channel", &[a.as_str(), b.as_str()], "Wide", " ", true),
        Code::InvalidEdit,
    );
    // Only spaces left is empty too.
    fails(
        &mut s2,
        replace("channel", &[b.as_str()], "Wide", "   ", false),
        Code::InvalidEdit,
    );
    assert_eq!(names(&s2, ItemKind::Channel), vec!["Local 1", "Wide"]);
    // The refusal names the item and says what to do.
    let outcome = s2.apply(&edit(replace("channel", &[b.as_str()], "wide", "", false)));
    let d = outcome.diagnostics.iter().next().unwrap();
    assert!(d.message.contains("Wide"), "{}", d.message);
    assert!(d.help.is_some());
    assert_eq!(d.location.item.as_ref().unwrap().name, "Wide");
}

#[test]
fn replace_in_names_refuses_line_breaks_and_empty_find() {
    let (mut s, ids) = session_with_names();
    let all: Vec<&str> = ids.iter().map(Id::as_str).collect();
    fails(
        &mut s,
        replace("channel", &all, "Local", "a\nb", true),
        Code::InvalidEdit,
    );
    fails(
        &mut s,
        replace("channel", &all, "", "x", true),
        Code::InvalidEdit,
    );
    fails(
        &mut s,
        replace("channel", &all, "Wide", "\t", true),
        Code::InvalidEdit,
    );
}

#[test]
fn replace_in_names_trims_and_skips_unchanged_names() {
    let (mut s, ids) = session_with_names();
    let all: Vec<&str> = ids.iter().map(Id::as_str).collect();
    // Nothing contains it: no change, no undo step.
    let steps_before = undo_steps(session_with_names().0);
    let (_, diags) = ok(&mut s, replace("channel", &all, "zzz", "x", false));
    assert!(diags.is_empty());
    assert_eq!(undo_steps(s), steps_before);
    // A name that would end in a space is trimmed, as when typing it.
    let (mut s, ids) = session_with_names();
    ok(
        &mut s,
        replace("channel", &[ids[0].as_str()], "1", "", true),
    );
    assert_eq!(names(&s, ItemKind::Channel)[0], "Local");
    // Replacing text with itself changes nothing.
    let (_, diags) = ok(
        &mut s,
        replace("channel", &[ids[0].as_str()], "Local", "Local", true),
    );
    assert!(diags.is_empty());
}

#[test]
fn replace_in_names_validates_ids_and_kind() {
    let (mut s, ids) = session_with_names();
    fails(
        &mut s,
        replace("channel", &[ids[0].as_str(), "ghost"], "Local", "X", true),
        Code::UnknownTarget,
    );
    fails(
        &mut s,
        replace("band", &[], "Local", "X", true),
        Code::UnknownTarget,
    );
    // No ids: nothing to do.
    let (_, diags) = ok(&mut s, replace("channel", &[], "Local", "X", true));
    assert!(diags.is_empty());
    assert_eq!(
        names(&s, ItemKind::Channel),
        vec!["Local 1", "local 2", "Wide"]
    );
}

// --- undo and redo -----------------------------------------------------------------------------

#[test]
fn undo_and_redo_restore_exact_states() {
    let mut s = sample();
    let mut states = vec![s.codeplug().clone()];
    let edits = [
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["simplex", "calling"], "field": "power", "value": "5"}),
        serde_json::json!({"op": "duplicate", "kind": "channel", "ids": ["repeater"], "with_membership": true}),
        serde_json::json!({"op": "delete", "kind": "talkgroup", "ids": ["local"]}),
        serde_json::json!({"op": "move", "kind": "channel", "ids": ["dmr-1"], "to": 0}),
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["calling"], "field": "mode", "value": "dmr"}),
        serde_json::json!({"op": "add", "kind": "zone", "values": {"name": "New"}}),
    ];
    for e in edits {
        ok(&mut s, e);
        states.push(s.codeplug().clone());
    }
    assert!(s.can_undo() && !s.can_redo());
    for expected in states.iter().rev().skip(1) {
        assert!(s.undo());
        assert_eq!(s.codeplug(), expected);
    }
    assert!(s.can_redo());
    for expected in states.iter().skip(1) {
        assert!(s.redo());
        assert_eq!(s.codeplug(), expected);
    }
    assert!(!s.redo());
}

#[test]
fn undo_stack_is_bounded_and_edits_clear_redo() {
    let mut s = sample();
    for i in 0..150 {
        ok(
            &mut s,
            serde_json::json!({"op": "set", "kind": "channel", "ids": ["simplex"], "field": "name", "value": format!("Name {i}")}),
        );
    }
    let mut count = 0;
    while s.undo() {
        count += 1;
    }
    assert_eq!(count, 100, "at most 100 steps are kept");
    assert!(s.can_redo());
    ok(
        &mut s,
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["simplex"], "field": "name", "value": "Fresh"}),
    );
    assert!(!s.can_redo(), "a new edit clears redo");
    assert!(!s.redo());
    // Failed edits and no-op edits are not steps.
    let mut e = empty_session();
    assert!(!e.undo() && !e.can_undo());
    fails(
        &mut e,
        serde_json::json!({"op": "delete", "kind": "channel", "ids": ["x"]}),
        Code::UnknownTarget,
    );
    assert!(!e.can_undo());
}

// --- view delta --------------------------------------------------------------------------------

/// What the page does: keeps rows by id and an order per kind, updated from deltas.
#[derive(Default)]
struct Mirror {
    rows: HashMap<ItemKind, HashMap<String, ViewRow>>,
    order: HashMap<ItemKind, Vec<String>>,
}

impl Mirror {
    fn apply(&mut self, delta: &ViewDelta) {
        for (kind, d) in &delta.kinds {
            let rows = self.rows.entry(*kind).or_default();
            for id in &d.removed {
                rows.remove(id.as_str());
            }
            for r in &d.rows {
                rows.insert(r.id.to_string(), r.clone());
            }
            if let Some(order) = &d.order {
                self.order
                    .insert(*kind, order.iter().map(ToString::to_string).collect());
            }
        }
    }

    /// The mirror equals a fresh full rendering (ignoring each row's `index`).
    fn assert_matches(&self, s: &Session, counts: plungle_core::model::Counts) {
        for kind in ALL_KINDS {
            let fresh = s.rows(kind);
            let rows = self.rows.get(&kind).cloned().unwrap_or_default();
            assert_eq!(rows.len(), fresh.len(), "{kind:?} row count");
            let order = self.order.get(&kind).cloned().unwrap_or_default();
            assert_eq!(
                order,
                fresh.iter().map(|r| r.id.to_string()).collect::<Vec<_>>(),
                "{kind:?} order"
            );
            for f in fresh {
                let m = rows
                    .get(f.id.as_str())
                    .unwrap_or_else(|| panic!("{kind:?} {} missing", f.id));
                assert_eq!(
                    (&m.cells, &m.values, &m.na, &m.members),
                    (&f.cells, &f.values, &f.na, &f.members),
                    "{kind:?} {}",
                    f.id
                );
            }
        }
        assert_eq!(counts, s.codeplug().counts());
    }
}

#[test]
fn view_delta_first_call_is_everything_then_only_changes() {
    let mut s = sample();
    let first = s.view_delta();
    assert_eq!(first.counts.channels, 4);
    assert_eq!(first.kinds[&ItemKind::Channel].rows.len(), 4);
    assert_eq!(
        first.kinds[&ItemKind::Channel]
            .order
            .as_ref()
            .unwrap()
            .len(),
        4
    );
    assert!(first.kinds[&ItemKind::Channel].removed.is_empty());
    assert!(
        !first.kinds.contains_key(&ItemKind::RadioId)
            || first.kinds[&ItemKind::RadioId].rows.len() == 1
    );
    // Nothing changed: empty delta.
    assert!(s.view_delta().kinds.is_empty());

    // A one-field edit sends one row and no order.
    ok(
        &mut s,
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["calling"], "field": "power", "value": "5"}),
    );
    let d = s.view_delta();
    assert_eq!(d.kinds.len(), 1);
    let ch = &d.kinds[&ItemKind::Channel];
    assert_eq!(ch.rows.len(), 1);
    assert_eq!(ch.rows[0].id.as_str(), "calling");
    assert_eq!(ch.rows[0].cells["power"], "5 W");
    assert!(ch.order.is_none() && ch.removed.is_empty());

    // Derived cells follow zone edits: the channel rows' "zones" and the zone's members.
    ok(
        &mut s,
        serde_json::json!({"op": "add_members", "kind": "zone", "id": "zone-b", "members": ["calling"]}),
    );
    let d = s.view_delta();
    let channel_rows = &d.kinds[&ItemKind::Channel].rows;
    assert_eq!(
        channel_rows.len(),
        1,
        "only the channel whose zones changed"
    );
    assert_eq!(channel_rows[0].cells["zones"], "Zone A, Zone B");
    assert_eq!(d.kinds[&ItemKind::Zone].rows[0].cells["members"], "3");
    assert!(d.kinds[&ItemKind::Zone].order.is_none());
    // Renaming a zone changes its channels' zones cells.
    ok(
        &mut s,
        serde_json::json!({"op": "set", "kind": "zone", "ids": ["zone-a"], "field": "name", "value": "Renamed"}),
    );
    let d = s.view_delta();
    assert_eq!(
        d.kinds[&ItemKind::Channel].rows.len(),
        4 - 1 /* dmr-1 is only in B */
    );
    // Undo updates the derived cells too.
    assert!(s.undo());
    let d = s.view_delta();
    assert!(
        d.kinds[&ItemKind::Channel]
            .rows
            .iter()
            .all(|r| !r.cells["zones"].contains("Renamed"))
    );
    // Talkgroup "used by" follows channel edits.
    ok(
        &mut s,
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["dmr-1"], "field": "talkgroup", "value": "world"}),
    );
    let d = s.view_delta();
    let used: HashMap<String, String> = d.kinds[&ItemKind::Talkgroup]
        .rows
        .iter()
        .map(|r| (r.id.to_string(), r.cells["used_by"].clone()))
        .collect();
    assert_eq!(used["local"], "1");
    assert_eq!(used["world"], "2");

    // Add, delete, and move report order; delete reports removed.
    let (applied, _) = ok(
        &mut s,
        serde_json::json!({"op": "add", "kind": "channel", "at": 1, "values": {"name": "New", "rx_frequency": "146.4"}}),
    );
    let d = s.view_delta();
    let ch = &d.kinds[&ItemKind::Channel];
    assert_eq!(ch.rows.len(), 1);
    assert_eq!(ch.rows[0].id, applied.created[0]);
    assert_eq!(ch.order.as_ref().unwrap()[1], applied.created[0]);
    ok(
        &mut s,
        serde_json::json!({"op": "delete", "kind": "channel", "ids": ["new"]}),
    );
    let d = s.view_delta();
    assert_eq!(d.kinds[&ItemKind::Channel].removed, [id("new")]);
    assert!(d.kinds[&ItemKind::Channel].order.is_some());
    ok(
        &mut s,
        serde_json::json!({"op": "move", "kind": "channel", "ids": ["calling"], "to": 0}),
    );
    let d = s.view_delta();
    let ch = &d.kinds[&ItemKind::Channel];
    assert!(ch.rows.is_empty(), "a move changes no row content");
    assert_eq!(ch.order.as_ref().unwrap()[0].as_str(), "calling");
    // JSON shape.
    let json = serde_json::to_value(&d).unwrap();
    assert!(json["kinds"]["channel"]["order"].is_array());
    assert_eq!(json["counts"]["channels"], 4);
}

#[test]
fn view_delta_mirror_stays_in_sync_across_edits_undo_and_redo() {
    let mut s = sample();
    let mut mirror = Mirror::default();
    let steps = [
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["simplex"], "field": "mode", "value": "dmr"}),
        serde_json::json!({"op": "duplicate", "kind": "channel", "ids": ["repeater"], "with_membership": true}),
        serde_json::json!({"op": "delete", "kind": "channel", "ids": ["simplex"]}),
        serde_json::json!({"op": "reorder", "kind": "zone", "order": ["zone-b", "zone-a"]}),
        serde_json::json!({"op": "set_members", "kind": "zone", "id": "zone-a", "members": []}),
        serde_json::json!({"op": "delete", "kind": "talkgroup", "ids": ["world"]}),
    ];
    let delta = s.view_delta();
    mirror.apply(&delta);
    mirror.assert_matches(&s, delta.counts);
    for e in steps {
        ok(&mut s, e);
        let delta = s.view_delta();
        mirror.apply(&delta);
        mirror.assert_matches(&s, delta.counts);
    }
    while s.undo() {
        let delta = s.view_delta();
        mirror.apply(&delta);
        mirror.assert_matches(&s, delta.counts);
    }
    while s.redo() {
        let delta = s.view_delta();
        mirror.apply(&delta);
        mirror.assert_matches(&s, delta.counts);
    }
}

// --- sorting -----------------------------------------------------------------------------------

#[test]
fn sorted_ids_compare_typed_values() {
    let mut s = empty_session();
    for (name, rx) in [
        ("b", "146.52"),
        ("A", "9.5"),
        ("c", "446.0"),
        ("D", "146.5"),
    ] {
        add_channel(&mut s, name, rx);
    }
    let sorted = |s: &Session, field: &str, desc: bool| -> Vec<String> {
        s.sorted_ids(ItemKind::Channel, field, desc)
            .iter()
            .map(ToString::to_string)
            .collect()
    };
    // 9.5 < 146.5 < 146.52 < 446 numerically (text order would put 146.5 first, 9.5 last).
    assert_eq!(sorted(&s, "rx_frequency", false), ["a", "d", "b", "c"]);
    assert_eq!(sorted(&s, "rx_frequency", true), ["c", "b", "d", "a"]);
    // Names ignore case.
    assert_eq!(sorted(&s, "name", false), ["a", "b", "c", "d"]);
    // Unknown field: current order.
    assert_eq!(sorted(&s, "nope", false), ["b", "a", "c", "d"]);
    // Ties keep the current order in both directions (stable).
    assert_eq!(sorted(&s, "power", false), ["b", "a", "c", "d"]);
    assert_eq!(sorted(&s, "power", true), ["b", "a", "c", "d"]);
    // Tones sort by value: CTCSS numerically, then DCS; blanks last in both directions.
    for (item, tone) in [("a", "100.0"), ("b", "88.5"), ("c", "D023N"), ("d", "")] {
        ok(
            &mut s,
            serde_json::json!({"op": "set", "kind": "channel", "ids": [item], "field": "rx_tone", "value": tone}),
        );
    }
    assert_eq!(sorted(&s, "rx_tone", false), ["b", "a", "c", "d"]);
    assert_eq!(sorted(&s, "rx_tone", true), ["c", "a", "b", "d"]);
    // Power and timeout: default first, then ascending; off last.
    for (item, p) in [("a", "5"), ("b", "0.5"), ("c", "default")] {
        ok(
            &mut s,
            serde_json::json!({"op": "set", "kind": "channel", "ids": [item], "field": "power", "value": p}),
        );
    }
    assert_eq!(sorted(&s, "power", false), ["c", "d", "b", "a"]);
    // Numbers, DMR fields blank for FM channels, references by name.
    ok(
        &mut s,
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["a"], "field": "mode", "value": "dmr"}),
    );
    assert_eq!(sorted(&s, "color_code", false)[0], "a");
    assert_eq!(
        sorted(&s, "color_code", true)[0],
        "a",
        "blank (n/a) rows sort last in either direction"
    );
    assert_eq!(sorted(&s, "color_code", false).len(), 4);
    // Talkgroup numbers numerically.
    add(
        &mut s,
        "talkgroup",
        serde_json::json!({"name": "ten", "number": "10"}),
    );
    add(
        &mut s,
        "talkgroup",
        serde_json::json!({"name": "nine", "number": "9"}),
    );
    let tgs: Vec<String> = s
        .sorted_ids(ItemKind::Talkgroup, "number", false)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(tgs, ["nine", "ten"]);
    // Sorting never changes the codeplug.
    let before = s.codeplug().clone();
    let _ = s.sorted_ids(ItemKind::Channel, "name", true);
    assert_eq!(s.codeplug(), &before);
}

#[test]
fn sorting_the_fixtures_does_not_panic() {
    for set in FIXTURE_SETS {
        let s = session_for(set);
        for kind in ALL_KINDS {
            let n = s.codeplug().counts();
            let expected = match kind {
                ItemKind::Channel => n.channels,
                ItemKind::Zone => n.zones,
                ItemKind::ScanList => n.scan_lists,
                ItemKind::Talkgroup => n.talkgroups,
                ItemKind::TalkgroupList => n.talkgroup_lists,
                _ => n.radio_ids,
            };
            for info in edit::fields(kind) {
                for desc in [false, true] {
                    let sorted = s.sorted_ids(kind, info.key, desc);
                    assert_eq!(sorted.len(), expected);
                    let unique: HashSet<_> = sorted.iter().collect();
                    assert_eq!(unique.len(), expected);
                }
            }
        }
    }
}

// --- validation --------------------------------------------------------------------------------

#[test]
fn validate_follows_edits_and_the_check_target() {
    let mut s = sample();
    let has = |d: &Diagnostics, code: Code| d.iter().any(|d| d.code == code);
    let diags = s.validate();
    assert!(has(&diags, Code::BandplanInUse));
    assert!(!has(&diags, Code::DanglingReference));
    // Out-of-band transmit shows up right after the edit.
    ok(
        &mut s,
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["simplex"], "field": "tx_frequency", "value": "25.0"}),
    );
    assert!(has(&s.validate(), Code::TxOutsideBands));
    assert!(s.undo());
    assert!(!has(&s.validate(), Code::TxOutsideBands));
    // Check target limits: OpenGD77 names are at most 16 characters.
    ok(
        &mut s,
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["simplex"], "field": "name", "value": "A name that is much too long"}),
    );
    assert!(!has(&s.validate(), Code::NameTooLong));
    s.set_check_target(Some("opengd77_rt3s".into())).unwrap();
    assert!(has(&s.validate(), Code::NameTooLong));
    s.set_check_target(None).unwrap();
    assert!(!has(&s.validate(), Code::NameTooLong));
    s.set_check_target(Some("plungle_json".into())).unwrap();
    let err = s
        .set_check_target(Some("no_such_radio".into()))
        .unwrap_err();
    assert_eq!(err.0.code, Code::UnknownTarget);
    // The AM channel check works against drivers without AM.
    s.set_check_target(Some("opengd77_rt3s".into())).unwrap();
    ok(
        &mut s,
        serde_json::json!({"op": "set", "kind": "channel", "ids": ["calling"], "field": "mode", "value": "am"}),
    );
    assert!(has(&s.validate(), Code::ModeUnsupported));
}

// --- export ------------------------------------------------------------------------------------

#[test]
fn no_op_edits_do_not_change_the_export() {
    for set in FIXTURE_SETS {
        let original = import_fixture(set);
        let mut s = Session::new(original.clone(), Bandplan::default_us());
        for kind in ALL_KINDS {
            let all_ids: Vec<Id> = s.rows(kind).into_iter().map(|r| r.id).collect();
            // Reordering to the same order, moving to where things already are, and re-adding
            // existing members change nothing.
            s.apply(&Edit::Reorder {
                kind,
                order: all_ids.clone(),
            })
            .value
            .expect("reorder");
            if let Some(first) = all_ids.first() {
                s.apply(&Edit::Move {
                    kind,
                    ids: vec![first.clone()],
                    to: 0,
                })
                .value
                .expect("move");
            }
        }
        // Set every first item's name to itself, and add existing members again.
        if let Some(c) = original.channels.first() {
            s.apply(&Edit::Set {
                kind: ItemKind::Channel,
                ids: vec![c.id.clone()],
                field: "name".into(),
                value: c.name.clone(),
            })
            .value
            .expect("set");
        }
        for z in &original.zones {
            s.apply(&Edit::AddMembers {
                kind: ItemKind::Zone,
                id: z.id.clone(),
                members: z.channels.clone(),
            })
            .value
            .expect("add members");
        }
        assert_eq!(s.codeplug(), &original, "{}", set.1);
        assert!(!s.can_undo());
        let plain = ops::export(&original, set.0);
        let edited = ops::export(s.codeplug(), set.0);
        assert_eq!(
            output_bytes(plain.value.unwrap()),
            output_bytes(edited.value.unwrap()),
            "{}",
            set.1
        );
    }
}

fn output_bytes(output: Output) -> Vec<(String, Vec<u8>)> {
    match output {
        Output::File { name, bytes } => vec![(name, bytes)],
        Output::Package(files) => files
            .iter()
            .map(|f| (f.path.clone(), f.bytes.clone()))
            .collect(),
    }
}

/// An edited fixture still exports.
#[test]
fn edited_fixture_exports_with_the_edit() {
    let mut s = session_for(FIXTURE_SETS[0]);
    let first = s.codeplug().channels[0].id.clone();
    ok(
        &mut s,
        serde_json::json!({"op": "set", "kind": "channel", "ids": [first.as_str()], "field": "name", "value": "Edited"}),
    );
    let output = ops::export(s.codeplug(), "opengd77_rt3s").value.unwrap();
    let text = String::from_utf8_lossy(
        &output_bytes(output)
            .into_iter()
            .find(|(n, _)| n.eq_ignore_ascii_case("Channels.csv"))
            .unwrap()
            .1,
    )
    .to_string();
    assert!(text.contains("Edited"));
}

// --- random command sequences ------------------------------------------------------------------

/// A tiny xorshift generator, so the test needs no dependency and is deterministic.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> Option<&'a T> {
        items.get(self.below(items.len()))
    }
}

const VALUE_POOL: [&str; 30] = [
    "",
    "146.52",
    "5",
    "0.5",
    "+0.6",
    "-5",
    "-300",
    "100.0",
    "88.5",
    "D023N",
    "fm",
    "dmr",
    "am",
    "true",
    "false",
    "default",
    "off",
    "180",
    "80%",
    "abc",
    "-1",
    "99999999",
    "1",
    "2",
    "15",
    "16",
    "always",
    "channel_free",
    "25",
    "Name",
];

fn random_edit(rng: &mut Rng, cp: &Codeplug) -> Edit {
    let kind = *rng.pick(&ALL_KINDS).unwrap();
    let ids_of_kind: Vec<Id> = ids_of(cp, kind).into_iter().map(Id::new).collect();
    // Mostly real ids, sometimes a stale one.
    let some_ids = |rng: &mut Rng| -> Vec<Id> {
        let n = rng.below(4);
        (0..n)
            .map(|_| {
                if rng.below(15) == 0 {
                    Id::new("stale")
                } else {
                    rng.pick(&ids_of_kind)
                        .cloned()
                        .unwrap_or_else(|| Id::new("none"))
                }
            })
            .collect()
    };
    match rng.below(11) {
        0 => {
            let mut values = std::collections::BTreeMap::new();
            for _ in 0..rng.below(5) {
                let infos = edit::fields(kind);
                let key = rng.pick(&infos).map_or("name", |f| f.key);
                values.insert(key.to_string(), rng.pick(&VALUE_POOL).unwrap().to_string());
            }
            if rng.below(3) > 0 {
                values.insert("name".into(), format!("New {}", rng.below(5)));
                values.insert("rx_frequency".into(), "146.5".into());
                values.insert("number".into(), "42".into());
            }
            Edit::Add {
                kind,
                at: (rng.below(3) > 0).then(|| rng.below(30)),
                values,
                members: Vec::new(),
            }
        }
        1 => Edit::Duplicate {
            kind,
            ids: some_ids(rng),
            with_membership: rng.below(2) == 0,
        },
        2 | 3 => Edit::Delete {
            kind,
            ids: some_ids(rng),
        },
        4..=6 => {
            let infos = edit::fields(kind);
            let field = if rng.below(20) == 0 {
                "bogus"
            } else {
                rng.pick(&infos).map_or("name", |f| f.key)
            };
            let mut value = rng.pick(&VALUE_POOL).unwrap().to_string();
            // References need real ids to succeed sometimes.
            if let Some(info) = infos.iter().find(|f| f.key == field)
                && let Some(target) = info.reference
                && rng.below(4) > 0
            {
                value = ids_of(cp, target)
                    .get(rng.below(5))
                    .cloned()
                    .unwrap_or_default();
            }
            Edit::Set {
                kind,
                ids: some_ids(rng),
                field: field.into(),
                value,
            }
        }
        7 => Edit::Move {
            kind,
            ids: some_ids(rng),
            to: rng.below(40),
        },
        10 => Edit::ReplaceInNames {
            kind,
            ids: some_ids(rng),
            find: ["a", "e", "Name", "1", " ", "zzz"][rng.below(6)].to_string(),
            replace: ["", "b", "X", " ", "Name"][rng.below(5)].to_string(),
            match_case: rng.below(2) == 0,
        },
        8 => {
            let mut order = ids_of_kind.clone();
            for i in (1..order.len()).rev() {
                order.swap(i, rng.below(i + 1));
            }
            if rng.below(8) == 0 {
                order.pop();
            }
            Edit::Reorder { kind, order }
        }
        _ => {
            let list_kind = *rng
                .pick(&[ItemKind::Zone, ItemKind::ScanList, ItemKind::TalkgroupList])
                .unwrap();
            let owners = ids_of(cp, list_kind);
            let member_kind = if list_kind == ItemKind::TalkgroupList {
                ItemKind::Talkgroup
            } else {
                ItemKind::Channel
            };
            let members: Vec<Id> = (0..rng.below(5))
                .filter_map(|_| {
                    ids_of(cp, member_kind)
                        .get(rng.below(30))
                        .cloned()
                        .map(Id::new)
                })
                .collect();
            let id = owners
                .get(rng.below(owners.len() + 1))
                .cloned()
                .unwrap_or_else(|| "stale".into());
            if rng.below(2) == 0 {
                Edit::SetMembers {
                    kind: list_kind,
                    id: Id::new(id),
                    members,
                }
            } else {
                Edit::AddMembers {
                    kind: list_kind,
                    id: Id::new(id),
                    members,
                }
            }
        }
    }
}

#[test]
fn random_command_sequences_never_panic_or_dangle() {
    for (seed, set) in [
        (0x9E37_79B9_7F4A_7C15_u64, FIXTURE_SETS[0]),
        (0x1234_5678_9ABC_DEF1, FIXTURE_SETS[1]),
        (0xDEAD_BEEF_CAFE_F00D, FIXTURE_SETS[3]),
    ] {
        let mut rng = Rng(seed);
        let mut s = session_for(set);
        let mut mirror = Mirror::default();
        let delta = s.view_delta();
        mirror.apply(&delta);
        assert_no_dangling(s.codeplug());
        let (mut applied, mut failed) = (0, 0);
        for step in 0..400 {
            let before = s.codeplug().clone();
            match rng.below(12) {
                0 => {
                    s.undo();
                }
                1 => {
                    s.redo();
                }
                _ => {
                    let e = random_edit(&mut rng, s.codeplug());
                    // Edits survive a JSON round trip.
                    let json = serde_json::to_string(&e).unwrap();
                    assert_eq!(serde_json::from_str::<Edit>(&json).unwrap(), e);
                    let outcome = s.apply(&e);
                    if outcome.value.is_some() {
                        applied += 1;
                        assert!(!outcome.has_errors(), "{e:?}: {:?}", outcome.diagnostics);
                    } else {
                        failed += 1;
                        assert!(outcome.has_errors());
                        assert_eq!(
                            s.codeplug(),
                            &before,
                            "step {step}: failed edit changed the codeplug: {e:?}"
                        );
                    }
                }
            }
            assert_no_dangling(s.codeplug());
            let delta = s.view_delta();
            mirror.apply(&delta);
            mirror.assert_matches(&s, delta.counts);
            let _ = s.validate();
        }
        assert!(
            applied > 50 && failed > 20,
            "applied {applied}, failed {failed}"
        );
        while s.undo() {}
        assert_no_dangling(s.codeplug());
    }
}

// --- performance -------------------------------------------------------------------------------

/// A 4000-channel Anytone-like codeplug: fixture channels (with their driver-specific columns)
/// cloned up to 4000, in zones of 250.
fn big_codeplug() -> Codeplug {
    let mut cp = import_fixture(FIXTURE_SETS[1]);
    println!("base fixture: {} channels", cp.channels.len());
    let originals = cp.channels.clone();
    assert!(!originals.is_empty());
    let mut n = 0;
    while cp.channels.len() < 4000 {
        let mut c = originals[n % originals.len()].clone();
        n += 1;
        c.id = Id::new(format!("big-{n}"));
        c.name = format!("Channel {n}");
        c.provenance = None;
        cp.channels.push(c);
    }
    cp.zones.clear();
    for (i, chunk) in cp.channels.chunks(250).enumerate() {
        cp.zones.push(plungle_core::model::Zone {
            id: Id::new(format!("zone-{i}")),
            name: format!("Zone {i}"),
            channels: chunk.iter().map(|c| c.id.clone()).collect(),
            provenance: None,
            extras: Default::default(),
        });
    }
    cp
}

/// Timings of one edit round trip on a 4000-channel codeplug. Run with
/// `cargo test -p plungle-core --release --test edit perf -- --ignored --nocapture`.
#[test]
#[ignore = "timing measurement, run by hand"]
fn perf_4000_channels() {
    use std::time::Instant;
    let mut s = Session::new(big_codeplug(), Bandplan::default_us());
    let extras: usize = s
        .codeplug()
        .channels
        .iter()
        .map(|c| c.extras.values().map(|v| v.len()).sum::<usize>())
        .sum();
    println!(
        "{} channels, {} extras values",
        s.codeplug().channels.len(),
        extras
    );
    let t = Instant::now();
    let first = s.view_delta();
    println!("first view_delta (everything): {:?}", t.elapsed());
    assert_eq!(first.counts.channels, 4000);

    let all: Vec<String> = s
        .codeplug()
        .channels
        .iter()
        .map(|c| c.id.to_string())
        .collect();
    let (id10, id20, id30, id40, id_last) = (
        all[10].clone(),
        all[20].clone(),
        all[30].clone(),
        all[40].clone(),
        all[3999].clone(),
    );
    let mut measure = |label: &str, e: serde_json::Value| {
        let t0 = Instant::now();
        let outcome = s.apply(&edit(e));
        assert!(outcome.value.is_some(), "{:?}", outcome.diagnostics);
        let t1 = Instant::now();
        let _ = s.validate();
        let t2 = Instant::now();
        let delta = s.view_delta();
        let t3 = Instant::now();
        println!(
            "{label:<28} apply {:>8.2?}  validate {:>8.2?}  view_delta {:>8.2?}  total {:>8.2?}  ({} changed rows)",
            t1 - t0,
            t2 - t1,
            t3 - t2,
            t3 - t0,
            delta.kinds.values().map(|k| k.rows.len()).sum::<usize>()
        );
    };
    measure(
        "set one field",
        serde_json::json!({"op": "set", "kind": "channel", "ids": [id10], "field": "name", "value": "Renamed"}),
    );
    measure(
        "set 4000 rows (bulk)",
        serde_json::json!({"op": "set", "kind": "channel", "ids": all, "field": "rx_tone", "value": "100.0"}),
    );
    measure(
        "duplicate one (+zone)",
        serde_json::json!({"op": "duplicate", "kind": "channel", "ids": [id20], "with_membership": true}),
    );
    measure(
        "delete one",
        serde_json::json!({"op": "delete", "kind": "channel", "ids": [id30]}),
    );
    measure(
        "move one",
        serde_json::json!({"op": "move", "kind": "channel", "ids": [id40], "to": 0}),
    );
    measure(
        "add zone member",
        serde_json::json!({"op": "add_members", "kind": "zone", "id": "zone-1", "members": [id_last]}),
    );
    let t = Instant::now();
    assert!(s.undo());
    let _ = s.validate();
    let _ = s.view_delta();
    println!("undo + validate + view_delta {:?}", t.elapsed());
    let t = Instant::now();
    let _ = s.sorted_ids(ItemKind::Channel, "rx_frequency", false);
    println!("sorted_ids (rx_frequency)    {:?}", t.elapsed());
}
