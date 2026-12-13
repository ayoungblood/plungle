//! Tests of merging (`plungle_core::merge`): fixtures merged with themselves and each other,
//! every resolution, reference rewriting, id collisions, and `Session::merge`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::*;
use plungle_core::bandplan::Bandplan;
use plungle_core::diagnostics::{Code, Diagnostic, Diagnostics, ItemKind, Severity};
use plungle_core::edit::{Edit, Session};
use plungle_core::merge::{self, Conflict, ItemResolution, MergeOptions, Resolution};
use plungle_core::model::{Codeplug, Mode};
use serde_json::{Value, json};

const RESOLUTIONS: [Resolution; 4] = [
    Resolution::KeepExisting,
    Resolution::KeepBoth,
    Resolution::Replace,
    Resolution::Combine,
];

// --- helpers ---------------------------------------------------------------------------------

/// A codeplug from JSON; `plungle_format` is added.
fn cp(mut json: Value) -> Codeplug {
    json["plungle_format"] = json!(1);
    serde_json::from_value(json).expect("valid codeplug JSON")
}

fn fm(id: &str, name: &str, rx_mhz: f64) -> Value {
    let hz = (rx_mhz * 1_000_000.0).round() as u64;
    json!({"id": id, "name": name, "rx_frequency": hz, "tx_frequency": hz,
           "mode": "fm", "bandwidth": 12500})
}

fn zone(id: &str, name: &str, channels: &[&str]) -> Value {
    json!({"id": id, "name": name, "channels": channels})
}

fn options(default: Resolution) -> MergeOptions {
    MergeOptions {
        default,
        per_item: Vec::new(),
    }
}

/// Merges and checks the result is consistent; returns the codeplug and diagnostics.
fn merged(base: &Codeplug, incoming: &Codeplug, options: &MergeOptions) -> (Codeplug, Diagnostics) {
    let outcome = merge::merge(base, incoming, options);
    assert!(!outcome.has_errors(), "{:?}", outcome.diagnostics);
    let result = outcome.value.expect("merge succeeds");
    assert_consistent(&result);
    (result, outcome.diagnostics)
}

fn channel_names(cp: &Codeplug) -> Vec<&str> {
    cp.channels.iter().map(|c| c.name.as_str()).collect()
}

fn zone_members<'a>(cp: &'a Codeplug, name: &str) -> Vec<&'a str> {
    let zone = cp.zones.iter().find(|z| z.name == name).expect("zone");
    zone.channels
        .iter()
        .map(|id| cp.channel(id).expect("member exists").name.as_str())
        .collect()
}

fn count_code(diags: &Diagnostics, code: Code) -> usize {
    diags.iter().filter(|d| d.code == code).count()
}

fn named_item_count(cp: &Codeplug) -> usize {
    let n = cp.counts();
    n.channels + n.zones + n.scan_lists + n.talkgroups + n.talkgroup_lists + n.radio_ids
}

// --- identical items -------------------------------------------------------------------------

#[test]
fn every_fixture_merged_with_itself_is_unchanged() {
    for set in 0..4 {
        let base = import_fixture(set);
        let all_conflicts = merge::conflicts(&base, &base);
        assert_eq!(
            all_conflicts.len(),
            named_item_count(&base),
            "fixture {set}"
        );
        assert!(all_conflicts.iter().all(|c| c.identical), "fixture {set}");
        for resolution in RESOLUTIONS {
            let outcome = merge::merge(&base, &base, &options(resolution));
            let result = outcome.value.unwrap();
            assert_eq!(result, base, "fixture {set}, {resolution:?}");
            // Everything is reported as identical, and nothing else.
            assert_eq!(
                count_code(&outcome.diagnostics, Code::IdenticalMerged),
                named_item_count(&base)
            );
            assert_eq!(outcome.diagnostics.len(), named_item_count(&base));
            assert!(
                outcome
                    .diagnostics
                    .iter()
                    .all(|d| d.severity == Severity::Info)
            );
        }
    }
}

#[test]
fn a_session_merging_itself_records_no_undo_step() {
    let base = import_fixture(ANYTONE);
    let mut session = Session::new(base.clone(), Bandplan::default_us());
    let outcome = session.merge(&base, &options(Resolution::KeepBoth));
    assert!(outcome.value.unwrap().created.is_empty());
    assert!(!session.can_undo());
    assert_eq!(session.codeplug(), &base);
}

#[test]
fn identical_means_same_content_ignoring_id_provenance_and_spacing_of_the_name_key() {
    let base = cp(json!({"channels": [fm("a", "Simplex", 146.52)]}));
    let mut same = cp(json!({"channels": [fm("other-id", "SIMPLEX ", 146.52)]}));
    // A different name spelling is not identical content (the name is part of it)...
    let found = merge::conflicts(&base, &same);
    assert_eq!(found.len(), 1);
    assert!(!found[0].identical);
    // ...but a different id and provenance are.
    same.channels[0].name = "Simplex".into();
    same.channels[0].provenance = Some(plungle_core::model::Provenance {
        driver: "x".into(),
        file: "f.csv".into(),
        line: 9,
    });
    let found = merge::conflicts(&base, &same);
    assert!(found[0].identical);
    assert_eq!(found[0].existing_id, id("a"));
    assert_eq!(found[0].incoming_id, id("other-id"));
    let (result, diags) = merged(&base, &same, &options(Resolution::KeepBoth));
    assert_eq!(result, base);
    assert_eq!(count_code(&diags, Code::IdenticalMerged), 1);
    // A changed setting is a real conflict.
    let mut different = same.clone();
    different.channels[0].rx_only = true;
    assert!(!merge::conflicts(&base, &different)[0].identical);
}

#[test]
fn identical_channels_must_also_refer_to_the_same_things() {
    // The same channel, but talkgroups with the same name differ: not identical.
    let channel = |tg: &str| {
        json!({"id": "d", "name": "D", "rx_frequency": 438_700_000, "tx_frequency": 438_700_000,
               "mode": "dmr", "timeslot": 1, "color_code": 1, "talkgroup": tg})
    };
    let base = cp(json!({"channels": [channel("t")],
        "talkgroups": [{"id": "t", "name": "T", "number": 91}]}));
    let same = cp(json!({"channels": [channel("t")],
        "talkgroups": [{"id": "t", "name": "T", "number": 91}]}));
    assert!(merge::conflicts(&base, &same).iter().all(|c| c.identical));
    let other = cp(json!({"channels": [channel("t")],
        "talkgroups": [{"id": "t", "name": "T", "number": 92}]}));
    // `conflicts` assumes the existing talkgroup is kept, so the channel would silently use a
    // different talkgroup: it is a conflict of its own, naming the talkgroups.
    let found = merge::conflicts(&base, &other);
    assert_eq!(found.len(), 2);
    assert!(found.iter().all(|c| !c.identical), "{found:#?}");
    assert_eq!(
        found[1].differences,
        vec!["Talkgroup: \"T\" (TG 91, group call) here, \"T\" (TG 92, group call) in the new one"]
    );
    // With "keep both" the incoming channel points at the renamed talkgroup copy.
    let (result, _) = merged(&base, &other, &options(Resolution::KeepBoth));
    assert_eq!(result.talkgroups.len(), 2);
    assert_eq!(result.channels.len(), 2);
    let renamed = result
        .channel(&id("d-2"))
        .or_else(|| result.channels.get(1))
        .unwrap();
    let Mode::Dmr(dmr) = &renamed.mode else {
        panic!("dmr")
    };
    let target = result.talkgroup(dmr.talkgroup.as_ref().unwrap()).unwrap();
    assert_eq!(target.name, "T 2");
    assert_eq!(target.number.value(), 92);
}

/// Base and incoming both have the channel "D" using the talkgroup "Local" and radio ID "Me", but
/// with different numbers (91/92, 1111111/2222222). The incoming codeplug also has a new channel
/// "E" using the same talkgroup and radio ID.
fn redirected_references() -> (Codeplug, Codeplug) {
    let channel = |name: &str, tg: &str, radio: &str| {
        json!({"id": name.to_lowercase(), "name": name, "rx_frequency": 438_700_000,
               "tx_frequency": 438_700_000, "mode": "dmr", "timeslot": 1, "color_code": 1,
               "talkgroup": tg, "radio_id": radio})
    };
    let base = cp(json!({
        "channels": [channel("D", "tg", "me")],
        "talkgroups": [{"id": "tg", "name": "Local", "number": 91}],
        "radio_ids": [{"id": "me", "name": "Me", "number": 1111111}],
    }));
    let incoming = cp(json!({
        "channels": [channel("D", "tg", "me"), channel("E", "tg", "me")],
        "talkgroups": [{"id": "tg", "name": "Local", "number": 92}],
        "radio_ids": [{"id": "me", "name": "Me", "number": 2222222}],
    }));
    (base, incoming)
}

#[test]
fn a_channel_using_a_skipped_differing_item_is_a_conflict_not_identical() {
    let (base, incoming) = redirected_references();
    // `conflicts` agrees with the merge: D is not identical, and says why.
    let found = merge::conflicts(&base, &incoming);
    let d = found.iter().find(|c| c.kind == ItemKind::Channel).unwrap();
    assert!(!d.identical);
    assert_eq!(
        d.differences,
        vec![
            "Talkgroup: \"Local\" (TG 91, group call) here, \"Local\" (TG 92, group call) in the new one",
            "Radio ID: \"Me\" (1111111) here, \"Me\" (2222222) in the new one",
        ]
    );
    let (result, diags) = merged(&base, &incoming, &options(Resolution::KeepExisting));
    assert_eq!(count_code(&diags, Code::IdenticalMerged), 0);
    // D: skipped with the usual warning. E: added, and says what it uses now.
    let kept = |name: &str| {
        diags
            .iter()
            .filter(|d| d.code == Code::ExistingKept && d.message.contains(name))
            .count()
    };
    assert_eq!(kept("\"D\""), 1, "{diags:?}");
    assert_eq!(channel_names(&result), vec!["D", "E"]);
}

#[test]
fn an_added_item_that_uses_a_skipped_differing_item_gets_a_warning() {
    let (base, incoming) = redirected_references();
    let (result, diags) = merged(&base, &incoming, &options(Resolution::KeepExisting));
    // E now uses the existing talkgroup and radio ID...
    let Mode::Dmr(dmr) = &result.channels[1].mode else {
        panic!("dmr")
    };
    assert_eq!(
        result
            .talkgroup(dmr.talkgroup.as_ref().unwrap())
            .unwrap()
            .number
            .value(),
        91
    );
    // ...and the merge says so, once for the channel, with before and after.
    let found: Vec<&Diagnostic> = diags
        .iter()
        .filter(|d| d.code == Code::MergeReferenceRedirected)
        .collect();
    assert_eq!(found.len(), 1, "{diags:?}");
    let d = found[0];
    assert_eq!(d.severity, Severity::Warning);
    assert_eq!(d.location.item.as_ref().unwrap().name, "E");
    assert!(d.message.contains("\"Local\" (TG 91, group call)"));
    assert!(d.message.contains("\"Me\" (1111111)"));
    let change = d.change.as_ref().unwrap();
    assert!(change.before.contains("(TG 92, group call)") && change.before.contains("(2222222)"));
    assert!(change.after.contains("(TG 91, group call)") && change.after.contains("(1111111)"));

    // Items added with "keep both" and replacements are reported too, when the talkgroup and
    // radio ID are kept as they were.
    for (resolution, expected) in [
        (Resolution::KeepBoth, ["D 2", "E"]),
        (Resolution::Replace, ["D", "E"]),
    ] {
        let mut o = options(resolution);
        for (kind, item) in [(ItemKind::Talkgroup, "tg"), (ItemKind::RadioId, "me")] {
            o.per_item.push(ItemResolution {
                kind,
                id: id(item),
                resolution: Resolution::KeepExisting,
            });
        }
        let (_, diags) = merged(&base, &incoming, &o);
        let names: Vec<&str> = diags
            .iter()
            .filter(|d| d.code == Code::MergeReferenceRedirected)
            .map(|d| d.location.item.as_ref().unwrap().name.as_str())
            .collect();
        assert_eq!(names, expected, "{resolution:?}");
    }
}

#[test]
fn unnamed_scan_lists_are_not_equal_to_each_other() {
    // Channels with an unnamed scan list each: the lists are different lists, so the channels
    // are not identical.
    let channel = |scan_list: &str| {
        let mut c = fm("c", "C", 146.52);
        c["scan"] = json!({"scan_list": scan_list});
        c
    };
    let list = |members: &[&str]| json!({"id": "s", "name": "", "channels": members});
    let base = cp(json!({"channels": [channel("s")], "scan_lists": [list(&["c"])]}));
    let other = cp(json!({"channels": [channel("s")], "scan_lists": [list(&[])]}));
    let found = merge::conflicts(&base, &other);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(!found[0].identical);
}

// --- merging two different codeplugs ---------------------------------------------------------

/// A scenario with conflicts of every kind, written out so the expected results are exact.
fn scenario() -> (Codeplug, Codeplug) {
    let base = cp(json!({
        "source": "base_driver",
        "channels": [fm("a", "A", 146.52), fm("b", "B", 146.94)],
        "zones": [zone("z", "Z", &["a"])],
    }));
    let incoming = cp(json!({
        "source": "incoming_driver",
        "channels": [fm("a", "a ", 146.55), fm("c", "C", 147.0)],
        "zones": [zone("z", "Z", &["a", "c"])],
    }));
    (base, incoming)
}

#[test]
fn new_items_are_appended_after_the_base_items() {
    let base = cp(json!({"channels": [fm("a", "A", 146.52)], "zones": [zone("z", "Z", &["a"])]}));
    let incoming = cp(
        json!({"channels": [fm("b", "B", 146.94), fm("c", "C", 147.0)],
        "zones": [zone("y", "Y", &["c", "b"])]}),
    );
    let (result, diags) = merged(&base, &incoming, &MergeOptions::default());
    assert_eq!(channel_names(&result), vec!["A", "B", "C"]);
    assert_eq!(zone_members(&result, "Y"), vec!["C", "B"]);
    assert_eq!(zone_members(&result, "Z"), vec!["A"]);
    assert!(diags.is_empty(), "{diags:?}");
    assert!(merge::conflicts(&base, &incoming).is_empty());
    // The base is not changed.
    assert_eq!(base.channels.len(), 1);
}

#[test]
fn keep_existing_skips_the_incoming_item_and_points_references_at_the_existing_one() {
    let (base, incoming) = scenario();
    let (result, diags) = merged(&base, &incoming, &options(Resolution::KeepExisting));
    assert_eq!(channel_names(&result), vec!["A", "B", "C"]);
    assert_eq!(result.channels[0], base.channels[0]);
    // Zone Z conflicts too and the existing one is kept as it was.
    assert_eq!(result.zones.len(), 1);
    assert_eq!(result.zones[0], base.zones[0]);
    assert_eq!(count_code(&diags, Code::ExistingKept), 2);
    // Both warn, name the item, and say what to do.
    for d in diags.iter().filter(|d| d.code == Code::ExistingKept) {
        assert_eq!(d.severity, Severity::Warning);
        assert!(d.help.is_some() && d.location.item.is_some());
    }
}

#[test]
fn keep_existing_rewrites_references_of_added_items() {
    // The new zone refers to a channel that is skipped: it must use the existing channel.
    let base = cp(json!({"channels": [fm("a", "A", 146.52)]}));
    let incoming = cp(
        json!({"channels": [fm("x", "A", 146.55), fm("c", "C", 147.0)],
        "zones": [zone("y", "Y", &["c", "x"])]}),
    );
    let (result, _) = merged(&base, &incoming, &options(Resolution::KeepExisting));
    assert_eq!(channel_names(&result), vec!["A", "C"]);
    assert_eq!(zone_members(&result, "Y"), vec!["C", "A"]);
    assert_eq!(result.zones[0].channels[1], id("a"));
    assert_eq!(result.channels[0].rx_frequency.hz(), 146_520_000);
}

#[test]
fn keep_both_adds_the_incoming_item_with_a_unique_name() {
    let (base, incoming) = scenario();
    let outcome = merge::merge(&base, &incoming, &options(Resolution::KeepBoth));
    let result = outcome.value.unwrap();
    assert_consistent(&result);
    // The name is trimmed before "2" is added.
    assert_eq!(channel_names(&result), vec!["A", "B", "a 2", "C"]);
    assert_eq!(result.channels[2].rx_frequency.hz(), 146_550_000);
    assert_eq!(zone_members(&result, "Z"), vec!["A"]);
    assert_eq!(zone_members(&result, "Z 2"), vec!["a 2", "C"]);
    assert_eq!(count_code(&outcome.diagnostics, Code::BothKept), 2);
    let d = outcome
        .diagnostics
        .iter()
        .find(|d| {
            d.code == Code::BothKept && d.location.item.as_ref().unwrap().kind == ItemKind::Channel
        })
        .unwrap();
    assert_eq!(d.severity, Severity::Info);
    assert!(d.message.contains("a 2"), "{}", d.message);
    let change = d.change.as_ref().unwrap();
    assert_eq!(change.before, "146.520 MHz FM");
    assert_eq!(change.after, "146.550 MHz FM");
}

#[test]
fn keep_both_names_stay_unique_when_the_numbered_name_is_taken() {
    let base = cp(json!({"channels": [fm("a", "A", 146.52), fm("a2", "A 2", 146.54)]}));
    let incoming = cp(json!({"channels": [fm("x", "a", 146.55), fm("y", "A", 146.56)]}));
    let (result, _) = merged(&base, &incoming, &options(Resolution::KeepBoth));
    // "A 2" is taken, then "a 3" is, so the second copy becomes "A 4".
    assert_eq!(channel_names(&result), vec!["A", "A 2", "a 3", "A 4"]);
}

#[test]
fn replace_keeps_the_existing_id_and_position() {
    let (base, incoming) = scenario();
    let outcome = merge::merge(&base, &incoming, &options(Resolution::Replace));
    let result = outcome.value.unwrap();
    assert_consistent(&result);
    // The channel is where it was, under the same id, with the incoming settings and name.
    assert_eq!(channel_names(&result), vec!["a ", "B", "C"]);
    assert_eq!(result.channels[0].id, id("a"));
    assert_eq!(result.channels[0].rx_frequency.hz(), 146_550_000);
    // The zone was replaced in place too, and refers to the replaced channel by its id.
    assert_eq!(result.zones.len(), 1);
    assert_eq!(result.zones[0].id, id("z"));
    assert_eq!(result.zones[0].channels, vec![id("a"), id("c")]);
    assert_eq!(count_code(&outcome.diagnostics, Code::ExistingReplaced), 2);
    assert!(
        outcome
            .diagnostics
            .iter()
            .filter(|d| d.code == Code::ExistingReplaced)
            .all(|d| d.severity == Severity::Warning)
    );
}

#[test]
fn references_to_a_replaced_item_stay_valid() {
    // A base zone and scan list refer to channel "a", which is replaced.
    let base = cp(json!({"channels": [fm("a", "A", 146.52)],
        "zones": [zone("z", "Z", &["a"])],
        "scan_lists": [zone("s", "S", &["a"])]}));
    let incoming = cp(json!({"channels": [fm("q", "A", 146.99)]}));
    let (result, _) = merged(&base, &incoming, &options(Resolution::Replace));
    assert_eq!(result.channels.len(), 1);
    assert_eq!(result.channels[0].rx_frequency.hz(), 146_990_000);
    assert_eq!(result.zones[0].channels, vec![id("a")]);
    assert_eq!(result.scan_lists[0].channels, vec![id("a")]);
}

#[test]
fn combine_merges_the_members_of_zones_and_lists() {
    let (base, incoming) = scenario();
    let outcome = merge::merge(&base, &incoming, &options(Resolution::Combine));
    let result = outcome.value.unwrap();
    assert_consistent(&result);
    // Channels can't be combined: the existing one stays, with a warning.
    assert_eq!(channel_names(&result), vec!["A", "B", "C"]);
    assert_eq!(result.channels[0], base.channels[0]);
    assert_eq!(
        count_code(&outcome.diagnostics, Code::CombineNotApplicable),
        1
    );
    let d = outcome
        .diagnostics
        .iter()
        .find(|d| d.code == Code::CombineNotApplicable)
        .unwrap();
    assert_eq!(d.severity, Severity::Warning);
    // The zone has the existing members, then the new ones (the skipped channel maps onto the
    // existing one, which is not repeated).
    assert_eq!(result.zones.len(), 1);
    assert_eq!(zone_members(&result, "Z"), vec!["A", "C"]);
    assert_eq!(count_code(&outcome.diagnostics, Code::ListsCombined), 1);
    assert_eq!(
        outcome
            .diagnostics
            .iter()
            .find(|d| d.code == Code::ListsCombined)
            .unwrap()
            .severity,
        Severity::Info
    );
}

#[test]
fn combine_keeps_the_existing_order_then_the_new_members() {
    let base = cp(
        json!({"channels": [fm("a", "A", 1.0), fm("b", "B", 2.0), fm("c", "C", 3.0)],
        "zones": [zone("z", "Z", &["c", "a"])],
        "talkgroups": [{"id": "t1", "name": "T1", "number": 1}],
        "talkgroup_lists": [{"id": "l", "name": "L", "talkgroups": ["t1"]}]}),
    );
    let incoming = cp(
        json!({"channels": [fm("a", "A", 1.0), fm("b", "B", 2.0), fm("d", "D", 4.0)],
        "zones": [zone("z", "z", &["b", "d", "a"])],
        "talkgroups": [{"id": "t1", "name": "T1", "number": 1}, {"id": "t2", "name": "T2", "number": 2}],
        "talkgroup_lists": [{"id": "l", "name": "L", "talkgroups": ["t2", "t1"]}]}),
    );
    let (result, _) = merged(&base, &incoming, &options(Resolution::Combine));
    assert_eq!(channel_names(&result), vec!["A", "B", "C", "D"]);
    assert_eq!(zone_members(&result, "Z"), vec!["C", "A", "B", "D"]);
    assert_eq!(result.talkgroup_lists.len(), 1);
    let members: Vec<_> = result.talkgroup_lists[0]
        .talkgroups
        .iter()
        .map(|t| result.talkgroup(t).unwrap().name.as_str())
        .collect();
    assert_eq!(members, vec!["T1", "T2"]);
}

#[test]
fn per_item_resolutions_override_the_default() {
    let (base, incoming) = scenario();
    let per_item = |channel: Resolution, zone: Resolution| MergeOptions {
        default: Resolution::KeepExisting,
        per_item: vec![
            ItemResolution {
                kind: ItemKind::Channel,
                id: id("a"),
                resolution: channel,
            },
            ItemResolution {
                kind: ItemKind::Zone,
                id: id("z"),
                resolution: zone,
            },
        ],
    };
    let (result, _) = merged(
        &base,
        &incoming,
        &per_item(Resolution::KeepBoth, Resolution::Combine),
    );
    assert_eq!(channel_names(&result), vec!["A", "B", "a 2", "C"]);
    assert_eq!(zone_members(&result, "Z"), vec!["A", "a 2", "C"]);
    let (result, _) = merged(
        &base,
        &incoming,
        &per_item(Resolution::Replace, Resolution::KeepExisting),
    );
    assert_eq!(channel_names(&result), vec!["a ", "B", "C"]);
    assert_eq!(zone_members(&result, "Z"), vec!["a "]);
    // The resolution for another kind with the same id does not apply.
    let mismatched = MergeOptions {
        default: Resolution::KeepExisting,
        per_item: vec![ItemResolution {
            kind: ItemKind::Zone,
            id: id("a"),
            resolution: Resolution::Replace,
        }],
    };
    let outcome = merge::merge(&base, &incoming, &mismatched);
    assert_eq!(count_code(&outcome.diagnostics, Code::MergeUnknownItem), 1);
    assert_eq!(
        channel_names(outcome.value.as_ref().unwrap()),
        vec!["A", "B", "C"]
    );
}

#[test]
fn a_resolution_for_an_unknown_item_is_ignored_with_a_warning() {
    let (base, incoming) = scenario();
    let options = MergeOptions {
        default: Resolution::KeepExisting,
        per_item: vec![ItemResolution {
            kind: ItemKind::Channel,
            id: id("nope"),
            resolution: Resolution::Replace,
        }],
    };
    let outcome = merge::merge(&base, &incoming, &options);
    let d = outcome
        .diagnostics
        .iter()
        .find(|d| d.code == Code::MergeUnknownItem)
        .unwrap();
    assert_eq!(d.severity, Severity::Warning);
    assert!(d.message.contains("nope") && d.help.is_some());
    assert_eq!(count_code(&outcome.diagnostics, Code::ExistingKept), 2);
}

#[test]
fn conflicts_list_what_a_front_end_needs() {
    let (base, incoming) = scenario();
    let found = merge::conflicts(&base, &incoming);
    assert_eq!(
        found,
        vec![
            Conflict {
                kind: ItemKind::Channel,
                incoming_id: id("a"),
                existing_id: id("a"),
                name: "a ".into(),
                identical: false,
                existing_summary: "146.520 MHz FM".into(),
                incoming_summary: "146.550 MHz FM".into(),
                differences: vec![
                    "RX MHz: 146.520 here, 146.550 in the new one".into(),
                    "TX MHz: 146.520 here, 146.550 in the new one".into(),
                ],
            },
            Conflict {
                kind: ItemKind::Zone,
                incoming_id: id("z"),
                existing_id: id("z"),
                name: "Z".into(),
                identical: false,
                existing_summary: "1 channel".into(),
                incoming_summary: "2 channels".into(),
                differences: vec![
                    "Channels only in the new one: \"C\"".into(),
                    // The zone's "a" is the incoming channel, which was skipped.
                    "Channels: \"A\" (146.520 MHz FM) here, \"a\" (146.550 MHz FM) in the new one"
                        .into(),
                ],
            },
        ]
    );
    // The JSON shape.
    let json = serde_json::to_value(&found[0]).unwrap();
    assert_eq!(json["kind"], "channel");
    assert_eq!(json["incoming_id"], "a");
    assert_eq!(json["identical"], false);
    assert_eq!(json["existing_summary"], "146.520 MHz FM");
    assert_eq!(json["differences"][0], found[0].differences[0]);
}

/// The first conflict of a channel (see `list_differences...` for other kinds).
fn first_conflict(base: &Codeplug, incoming: &Codeplug) -> Conflict {
    conflict_of(base, incoming, ItemKind::Channel)
}

fn conflict_of(base: &Codeplug, incoming: &Codeplug, kind: ItemKind) -> Conflict {
    merge::conflicts(base, incoming)
        .into_iter()
        .find(|c| c.kind == kind)
        .expect("a conflict")
}

#[test]
fn differences_name_the_fields_that_the_summary_does_not_show() {
    // Same frequency and mode, so the summaries read the same.
    let mut a = fm("a", "A", 146.52);
    a["tx_tone"] = json!({"ctcss": 100.0});
    let mut b = fm("a", "A", 146.52);
    b["tx_tone"] = json!({"ctcss": 123.0});
    b["rx_only"] = json!(true);
    let conflict = first_conflict(&cp(json!({"channels": [a]})), &cp(json!({"channels": [b]})));
    assert_eq!(conflict.existing_summary, conflict.incoming_summary);
    assert!(!conflict.identical);
    assert_eq!(
        conflict.differences,
        vec![
            "CTCSS/DCS TX: 100.0 here, 123.0 in the new one",
            "RX only: No here, Yes in the new one",
        ]
    );
    // Identical items have none.
    let same = first_conflict(
        &cp(json!({"channels": [fm("a", "A", 146.52)]})),
        &cp(json!({"channels": [fm("b", "A", 146.52)]})),
    );
    assert!(same.identical && same.differences.is_empty());
}

#[test]
fn differences_compare_references_by_name_and_show_missing_ones_as_none() {
    let with_list = |list_id: &str, list_name: &str| {
        let mut c = fm("a", "A", 146.52);
        c["scan"] = json!({"scan_list": list_id});
        cp(json!({"channels": [c], "scan_lists": [zone(list_id, list_name, &["a"])]}))
    };
    // Different ids, same name: no difference.
    let conflicts = merge::conflicts(&with_list("s1", "Local"), &with_list("s2", "Local"));
    assert!(conflicts.iter().all(|c| c.identical), "{conflicts:?}");
    // Different names.
    let conflict = first_conflict(&with_list("s1", "Local"), &with_list("s2", "Travel"));
    assert_eq!(
        conflict.differences,
        vec!["Scan list: Local here, Travel in the new one"]
    );
    // One side has none.
    let plain = cp(json!({"channels": [fm("a", "A", 146.52)]}));
    let conflict = first_conflict(&plain, &with_list("s2", "Travel"));
    assert_eq!(
        conflict.differences,
        vec!["Scan list: none here, Travel in the new one"]
    );
}

#[test]
fn fields_that_apply_to_one_side_only_are_not_listed() {
    let dmr = json!({"id": "a", "name": "A", "rx_frequency": 146_520_000, "tx_frequency": 146_520_000,
                     "mode": "dmr", "timeslot": 1, "color_code": 1});
    let conflict = first_conflict(
        &cp(json!({"channels": [fm("a", "A", 146.52)]})),
        &cp(json!({"channels": [dmr]})),
    );
    assert_eq!(
        conflict.differences,
        vec!["Mode: FM here, DMR in the new one"]
    );
}

#[test]
fn list_differences_name_the_members_or_the_order() {
    let channels = || {
        json!([
            fm("a", "A", 146.52),
            fm("b", "B", 146.94),
            fm("c", "C", 147.0)
        ])
    };
    let list =
        |members: &[&str]| cp(json!({"channels": channels(), "zones": [zone("z", "Z", members)]}));
    let diff = |a: &[&str], b: &[&str]| conflict_of(&list(a), &list(b), ItemKind::Zone).differences;
    assert_eq!(
        diff(&["a", "b"], &["a", "c"]),
        vec!["Channels only here: \"B\"; only in the new one: \"C\""]
    );
    assert_eq!(
        diff(&["a", "b"], &["b", "a"]),
        vec!["Channels: in a different order"]
    );
    assert_eq!(
        diff(&["a"], &["a", "b", "c"]),
        vec!["Channels only in the new one: \"B\" and \"C\""]
    );
}

#[test]
fn many_differences_are_limited_with_a_count() {
    let mut a = fm("a", "A", 146.52);
    let mut b = fm("a", "A", 146.52);
    for (key, mine, theirs) in [
        ("rx_tone", json!({"ctcss": 100.0}), json!({"ctcss": 110.9})),
        ("tx_tone", json!({"ctcss": 100.0}), json!({"ctcss": 110.9})),
        ("rx_only", json!(false), json!(true)),
        ("bandwidth", json!(12500), json!(25000)),
        (
            "tx_timeout",
            json!({"seconds": 60}),
            json!({"seconds": 120}),
        ),
        (
            "power",
            json!({"milliwatts": 1000}),
            json!({"milliwatts": 5000}),
        ),
        ("squelch", json!({"percent": 1}), json!({"percent": 2})),
    ] {
        a[key] = mine;
        b[key] = theirs;
    }
    let (a, b) = (cp(json!({"channels": [a]})), cp(json!({"channels": [b]})));
    let conflict = first_conflict(&a, &b);
    assert_eq!(conflict.differences.len(), 7, "{:?}", conflict.differences);
    assert!(
        conflict.differences[6].starts_with("and "),
        "{:?}",
        conflict.differences
    );
    assert!(conflict.differences[6].ends_with(" more"));

    // The message carries three at most.
    let (_, diags) = merged(&a, &b, &options(Resolution::KeepExisting));
    let message = &diags
        .iter()
        .find(|d| d.code == Code::ExistingKept)
        .unwrap()
        .message;
    assert!(
        message.contains("Power: 1 W here, 5 W in the new one"),
        "{message}"
    );
    assert!(message.contains("; and 4 more)"), "{message}");
    assert_eq!(message.matches(" here, ").count(), 1 + 3, "{message}");
}

#[test]
fn messages_include_the_differences() {
    let mut a = fm("a", "A", 146.52);
    a["tx_tone"] = json!({"ctcss": 100.0});
    let mut b = fm("a", "A", 146.52);
    b["tx_tone"] = json!({"ctcss": 123.0});
    let (a, b) = (cp(json!({"channels": [a]})), cp(json!({"channels": [b]})));
    for (resolution, code) in [
        (Resolution::KeepExisting, Code::ExistingKept),
        (Resolution::Replace, Code::ExistingReplaced),
        (Resolution::KeepBoth, Code::BothKept),
    ] {
        let (_, diags) = merged(&a, &b, &options(resolution));
        let message = &diags.iter().find(|d| d.code == code).unwrap().message;
        assert!(
            message.contains("(146.520 MHz FM here, 146.520 MHz FM in the new one; CTCSS/DCS TX: 100.0 here, 123.0 in the new one)"),
            "{message}"
        );
    }
}

#[test]
fn summaries_describe_each_kind() {
    let base = cp(json!({}));
    let incoming = cp(json!({
        "channels": [fm("a", "A", 146.52),
            {"id": "d", "name": "D", "rx_frequency": 438_700_000, "tx_frequency": 438_700_000,
             "mode": "dmr", "timeslot": 1, "color_code": 1}],
        "talkgroups": [{"id": "t", "name": "T", "number": 91},
            {"id": "p", "name": "P", "number": 3100, "call_type": "private"},
            {"id": "c", "name": "C", "number": 16777215, "call_type": "all_call"}],
        "radio_ids": [{"id": "r", "name": "R", "number": 1234567}],
        "zones": [zone("z", "Z", &["a", "d"])],
        "scan_lists": [zone("s", "S", &["a"])],
        "talkgroup_lists": [{"id": "l", "name": "L", "talkgroups": ["t", "p", "c"]}]}));
    // Merge it into itself to get the conflicts.
    let found = merge::conflicts(&incoming, &incoming);
    let summaries: Vec<(ItemKind, &str)> = found
        .iter()
        .map(|c| (c.kind, c.incoming_summary.as_str()))
        .collect();
    for (kind, text) in [
        (ItemKind::Channel, "146.520 MHz FM"),
        (ItemKind::Channel, "438.700 MHz DMR"),
        (ItemKind::Talkgroup, "TG 91, group call"),
        (ItemKind::Talkgroup, "TG 3100, private call"),
        (ItemKind::Talkgroup, "TG 16777215, all call"),
        (ItemKind::RadioId, "1234567"),
        (ItemKind::Zone, "2 channels"),
        (ItemKind::ScanList, "1 channel"),
        (ItemKind::TalkgroupList, "3 talkgroups"),
    ] {
        assert!(
            summaries.contains(&(kind, text)),
            "{kind:?} {text}: {summaries:?}"
        );
    }
    assert_eq!(base.counts().channels, 0);
}

// --- duplicates inside the incoming codeplug -------------------------------------------------

#[test]
fn names_repeated_inside_the_incoming_codeplug_are_conflicts_too() {
    let base = cp(json!({"channels": [fm("b", "B", 2.0)]}));
    let incoming = cp(
        json!({"channels": [fm("d1", "Dup", 1.0), fm("d2", "dup", 1.5), fm("d3", "Dup", 1.0)],
        "zones": [zone("z", "Z", &["d1", "d2", "d3"])]}),
    );
    let found = merge::conflicts(&base, &incoming);
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].incoming_id, id("d2"));
    // The first "Dup" was added as it was; the others conflict with it.
    assert_eq!(found[0].existing_id, id("d1"));
    assert!(!found[0].identical);
    assert!(found[1].identical, "{found:?}");
    assert_eq!(found[1].incoming_id, id("d3"));

    let (result, _) = merged(&base, &incoming, &options(Resolution::KeepExisting));
    assert_eq!(channel_names(&result), vec!["B", "Dup"]);
    // All three references in the zone mean the one channel that was kept.
    assert_eq!(zone_members(&result, "Z"), vec!["Dup"]);

    let (result, _) = merged(&base, &incoming, &options(Resolution::KeepBoth));
    assert_eq!(channel_names(&result), vec!["B", "Dup", "dup 2"]);
    assert_eq!(zone_members(&result, "Z"), vec!["Dup", "dup 2"]);

    // Each later "Dup" replaces the one before it, so the last one is what is left.
    let (result, _) = merged(&base, &incoming, &options(Resolution::Replace));
    assert_eq!(channel_names(&result), vec!["B", "Dup"]);
    assert_eq!(result.channels[1].rx_frequency.hz(), 1_000_000);
}

#[test]
fn names_repeated_in_the_base_are_matched_by_content() {
    // The base has two items of the same name; the incoming codeplug has the same two.
    let base = cp(json!({"channels": [fm("a", "Same", 1.0), fm("b", "Same", 2.0)]}));
    let (result, diags) = merged(&base, &base.clone(), &options(Resolution::KeepBoth));
    assert_eq!(result, base);
    assert_eq!(count_code(&diags, Code::IdenticalMerged), 2);
}

#[test]
fn items_without_a_name_never_conflict() {
    let mut blank = fm("a", "", 1.0);
    blank["name"] = json!("  ");
    let base = cp(json!({"channels": [blank.clone()]}));
    let (result, diags) = merged(&base, &base.clone(), &options(Resolution::KeepExisting));
    assert_eq!(result.channels.len(), 2);
    assert!(diags.is_empty());
}

// --- ids and references ----------------------------------------------------------------------

#[test]
fn colliding_ids_are_reallocated_and_references_rewritten() {
    // Everything has the same id in both codeplugs, and the incoming items are all different.
    let base = cp(json!({
        "channels": [fm("x", "Base channel", 146.52)],
        "zones": [zone("x", "Base zone", &["x"])],
        "scan_lists": [zone("x", "Base scan", &["x"])],
        "talkgroups": [{"id": "x", "name": "Base TG", "number": 1}],
        "talkgroup_lists": [{"id": "x", "name": "Base list", "talkgroups": ["x"]}],
        "radio_ids": [{"id": "x", "name": "Base ID", "number": 111}],
    }));
    let incoming = cp(json!({
        "channels": [{"id": "x", "name": "New channel", "rx_frequency": 438_700_000,
            "tx_frequency": 438_700_000, "mode": "dmr", "timeslot": 2, "color_code": 3,
            "talkgroup": "x", "talkgroup_list": "x", "radio_id": "x",
            "scan": {"scan_list": "x"}}],
        "zones": [zone("x", "New zone", &["x"])],
        "scan_lists": [zone("x", "New scan", &["x"])],
        "talkgroups": [{"id": "x", "name": "New TG", "number": 2}],
        "talkgroup_lists": [{"id": "x", "name": "New list", "talkgroups": ["x"]}],
        "radio_ids": [{"id": "x", "name": "New ID", "number": 222}],
    }));
    let (result, diags) = merged(&base, &incoming, &MergeOptions::default());
    assert!(diags.is_empty(), "{diags:?}");
    assert_eq!(result.counts().channels, 2);
    // The base is untouched.
    assert_eq!(result.channels[0], base.channels[0]);
    assert_eq!(result.zones[0], base.zones[0]);
    // Every incoming reference points at the incoming item, not the base item with the same id.
    let ch = &result.channels[1];
    let Mode::Dmr(dmr) = &ch.mode else {
        panic!("dmr")
    };
    assert_eq!(
        result
            .talkgroup(dmr.talkgroup.as_ref().unwrap())
            .unwrap()
            .name,
        "New TG"
    );
    let list = result
        .talkgroup_lists
        .iter()
        .find(|l| Some(&l.id) == dmr.talkgroup_list.as_ref())
        .unwrap();
    assert_eq!(list.name, "New list");
    assert_eq!(
        result.talkgroup(&list.talkgroups[0]).unwrap().name,
        "New TG"
    );
    let radio = result
        .radio_ids
        .iter()
        .find(|r| Some(&r.id) == dmr.radio_id.as_ref())
        .unwrap();
    assert_eq!(radio.name, "New ID");
    let scan = result
        .scan_lists
        .iter()
        .find(|s| Some(&s.id) == ch.scan.scan_list.as_ref())
        .unwrap();
    assert_eq!(scan.name, "New scan");
    assert_eq!(
        result.channel(&scan.channels[0]).unwrap().name,
        "New channel"
    );
    assert_eq!(zone_members(&result, "New zone"), vec!["New channel"]);
}

#[test]
fn reallocated_ids_do_not_take_ids_that_later_items_keep() {
    // "a" collides and is re-allocated from its name, which would be "a-2": already used by
    // the next incoming item, which keeps it.
    let base = cp(json!({"channels": [fm("a", "Base", 1.0)]}));
    let incoming = cp(json!({"channels": [fm("a", "a", 2.0), fm("a-2", "Second", 3.0)]}));
    let (result, _) = merged(&base, &incoming, &MergeOptions::default());
    let ids: Vec<_> = result.channels.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids.len(), 3);
    assert_eq!(result.channels[2].id, id("a-2"));
}

#[test]
fn an_incoming_id_repeated_inside_the_codeplug_keeps_ids_unique() {
    let base = cp(json!({}));
    let incoming = cp(json!({"channels": [fm("x", "One", 1.0), fm("x", "Two", 2.0)]}));
    let (result, _) = merged(&base, &incoming, &MergeOptions::default());
    assert_eq!(channel_names(&result), vec!["One", "Two"]);
}

#[test]
fn references_to_missing_items_in_the_incoming_codeplug_are_removed_with_a_warning() {
    let base = cp(json!({}));
    let incoming = cp(json!({
        "channels": [{"id": "d", "name": "D", "rx_frequency": 1, "tx_frequency": 1,
            "mode": "dmr", "timeslot": 1, "color_code": 1, "talkgroup": "ghost",
            "scan": {"scan_list": "ghost"}}],
        "zones": [zone("z", "Z", &["d", "ghost"])]}));
    let outcome = merge::merge(&base, &incoming, &MergeOptions::default());
    let result = outcome.value.unwrap();
    assert_consistent(&result);
    assert_eq!(result.zones[0].channels, vec![id("d")]);
    let dropped: Vec<&Diagnostic> = outcome
        .diagnostics
        .iter()
        .filter(|d| d.code == Code::MergeReferenceDropped)
        .collect();
    assert_eq!(dropped.len(), 3);
    for d in dropped {
        assert_eq!(d.severity, Severity::Warning);
        assert!(d.message.contains("ghost") && d.help.is_some());
        assert!(d.location.field.is_some() && d.location.item.is_some());
    }
}

#[test]
fn channels_and_scan_lists_that_refer_to_each_other_merge_consistently() {
    let channel = |scan: &str| {
        let mut c = fm("a", "A", 146.52);
        c["scan"] = json!({"scan_list": scan});
        c
    };
    let base = cp(json!({"channels": [channel("s")], "scan_lists": [zone("s", "S", &["a"])]}));
    // Same content, different ids: everything is identical.
    let same = cp(
        json!({"channels": [{"id": "ch", "scan": {"scan_list": "sl"},
        "name": "A", "rx_frequency": 146_520_000, "tx_frequency": 146_520_000,
        "mode": "fm", "bandwidth": 12500}],
        "scan_lists": [zone("sl", "S", &["ch"])]}),
    );
    assert!(merge::conflicts(&base, &same).iter().all(|c| c.identical));
    for resolution in RESOLUTIONS {
        let (result, _) = merged(&base, &same, &options(resolution));
        assert_eq!(result, base, "{resolution:?}");
    }
    // A scan list with the same name but another member list is a conflict, and the new
    // channel points at the scan list that was kept.
    let other = cp(json!({"channels": [channel("s"), fm("b", "B", 146.94)],
        "scan_lists": [zone("s", "S", &["a", "b"])]}));
    let (result, _) = merged(&base, &other, &options(Resolution::KeepBoth));
    assert_eq!(result.scan_lists.len(), 2);
    assert_eq!(result.channels.len(), 2);
    let kept_both = result.scan_lists.iter().find(|s| s.name == "S 2").unwrap();
    assert_eq!(kept_both.channels.len(), 2);
    assert!(result.channels[1].scan.scan_list.is_none());
}

#[test]
fn merging_into_an_empty_codeplug_gives_the_incoming_items() {
    for set in 0..4 {
        let incoming = import_fixture(set);
        let (result, diags) = merged(&Codeplug::default(), &incoming, &MergeOptions::default());
        // Only the driver-specific settings are left behind.
        assert!(
            diags.iter().all(|d| d.code == Code::MergeExtrasDropped),
            "{diags:?}"
        );
        assert_eq!(result.channels, incoming.channels, "fixture {set}");
        assert_eq!(result.zones, incoming.zones);
        assert_eq!(result.scan_lists, incoming.scan_lists);
        assert_eq!(result.talkgroups, incoming.talkgroups);
        assert_eq!(result.talkgroup_lists, incoming.talkgroup_lists);
        assert_eq!(result.radio_ids, incoming.radio_ids);
    }
}

// --- the codeplug as a whole -----------------------------------------------------------------

#[test]
fn source_and_extras_come_from_the_base() {
    let mut base = cp(json!({"source": "base_driver"}));
    base.extras
        .insert("drv".into(), [("k".to_string(), "base".to_string())].into());
    let mut incoming = cp(json!({"source": "incoming_driver"}));
    incoming
        .extras
        .insert("other".into(), [("k".to_string(), "x".to_string())].into());
    let outcome = merge::merge(&base, &incoming, &MergeOptions::default());
    let result = outcome.value.unwrap();
    assert_eq!(result.source.as_deref(), Some("base_driver"));
    assert_eq!(result.extras, base.extras);
    assert_eq!(result.plungle_format, base.plungle_format);
    assert_eq!(
        count_code(&outcome.diagnostics, Code::MergeExtrasDropped),
        1
    );
    let d = outcome.diagnostics.iter().next().unwrap();
    assert_eq!(d.severity, Severity::Info);
    assert!(d.help.is_some());
    // Equal extras (merging a codeplug with itself) are not mentioned.
    let outcome = merge::merge(&base, &base, &MergeOptions::default());
    assert!(outcome.diagnostics.is_empty());
}

// --- two different fixtures ------------------------------------------------------------------

#[test]
fn any_two_fixtures_merge_into_a_consistent_codeplug() {
    for first in 0..4 {
        for second in 0..4 {
            let base = import_fixture(first);
            let incoming = import_fixture(second);
            let found = merge::conflicts(&base, &incoming);
            for resolution in RESOLUTIONS {
                let outcome = merge::merge(&base, &incoming, &options(resolution));
                let result = outcome.value.unwrap();
                let label = format!("{first} + {second}, {resolution:?}");
                assert_consistent(&result);
                // The base items come first, unchanged unless replaced or combined.
                if resolution == Resolution::KeepExisting || resolution == Resolution::KeepBoth {
                    assert_eq!(
                        result.channels[..base.channels.len()],
                        base.channels[..],
                        "{label}"
                    );
                    assert_eq!(
                        result.talkgroups[..base.talkgroups.len()],
                        base.talkgroups[..],
                        "{label}"
                    );
                }
                // Every conflict is reported, with severity by what happened to it.
                let reported = outcome
                    .diagnostics
                    .iter()
                    .filter(|d| {
                        matches!(
                            d.code,
                            Code::IdenticalMerged
                                | Code::ExistingKept
                                | Code::BothKept
                                | Code::ExistingReplaced
                                | Code::ListsCombined
                                | Code::CombineNotApplicable
                        )
                    })
                    .count();
                assert_eq!(reported, found.len(), "{label}");
                // Counts: new items are added, conflicts add one only with "keep both".
                let new_channels = incoming.channels.len()
                    - found.iter().filter(|c| c.kind == ItemKind::Channel).count();
                let kept_both = found
                    .iter()
                    .filter(|c| c.kind == ItemKind::Channel && !c.identical)
                    .count();
                let expected = base.channels.len()
                    + new_channels
                    + if resolution == Resolution::KeepBoth {
                        kept_both
                    } else {
                        0
                    };
                // (Names repeated inside one codeplug can make this differ by the duplicates,
                // which are conflicts too and so are already in `found`.)
                assert_eq!(result.channels.len(), expected, "{label}");
            }
        }
    }
}

#[test]
fn added_channels_keep_pointing_at_items_with_the_same_names() {
    // Whatever the resolution, a channel from the incoming codeplug that was added unchanged
    // refers to a talkgroup, list, radio ID, and scan list of the same name as before (or, for
    // "keep both", the same name with a number).
    let incoming = import_fixture(ANYTONE);
    let base = import_fixture(OPENGD77);
    for resolution in [Resolution::KeepExisting, Resolution::KeepBoth] {
        let (result, _) = merged(&base, &incoming, &options(resolution));
        let mut checked = 0;
        for original in &incoming.channels {
            let Some(copy) = result.channels.iter().find(|c| {
                c.provenance == original.provenance && c.name.starts_with(&original.name)
            }) else {
                continue;
            };
            let same_name = |before: &str, after: &str| {
                after
                    .trim()
                    .to_lowercase()
                    .starts_with(&before.trim().to_lowercase())
            };
            if let (Mode::Dmr(a), Mode::Dmr(b)) = (&original.mode, &copy.mode) {
                if let (Some(x), Some(y)) = (&a.talkgroup, &b.talkgroup) {
                    let (x, y) = (incoming.talkgroup(x).unwrap(), result.talkgroup(y).unwrap());
                    assert!(same_name(&x.name, &y.name), "{} -> {}", x.name, y.name);
                    checked += 1;
                }
                if let (Some(x), Some(y)) = (&a.talkgroup_list, &b.talkgroup_list) {
                    let x = incoming
                        .talkgroup_lists
                        .iter()
                        .find(|l| &l.id == x)
                        .unwrap();
                    let y = result.talkgroup_lists.iter().find(|l| &l.id == y).unwrap();
                    assert!(same_name(&x.name, &y.name), "{} -> {}", x.name, y.name);
                }
                if let (Some(x), Some(y)) = (&a.radio_id, &b.radio_id) {
                    let x = incoming.radio_ids.iter().find(|l| &l.id == x).unwrap();
                    let y = result.radio_ids.iter().find(|l| &l.id == y).unwrap();
                    assert!(same_name(&x.name, &y.name), "{} -> {}", x.name, y.name);
                }
            }
            if let (Some(x), Some(y)) = (&original.scan.scan_list, &copy.scan.scan_list) {
                let x = incoming.scan_lists.iter().find(|l| &l.id == x).unwrap();
                let y = result.scan_lists.iter().find(|l| &l.id == y).unwrap();
                assert!(same_name(&x.name, &y.name), "{} -> {}", x.name, y.name);
            }
        }
        assert!(checked > 0, "{resolution:?}");
    }
}

#[test]
fn merging_a_large_codeplug_with_a_small_one_keeps_every_reference() {
    let base = import_fixture(RMHAM);
    let incoming = import_fixture(ANYTONE);
    let (result, _) = merged(&base, &incoming, &options(Resolution::KeepBoth));
    assert!(result.channels.len() > base.channels.len());
    // The same codeplugs the other way round.
    let (result, _) = merged(&incoming, &base, &options(Resolution::Replace));
    assert!(result.channels.len() > incoming.channels.len());
}

// --- merge_all -------------------------------------------------------------------------------

#[test]
fn merge_all_folds_left_to_right() {
    let one = cp(json!({"channels": [fm("a", "A", 1.0), fm("s", "Shared", 5.0)]}));
    let two = cp(json!({"channels": [fm("b", "B", 2.0), fm("s", "Shared", 6.0)]}));
    let three = cp(json!({"channels": [fm("c", "C", 3.0), fm("s", "Shared", 7.0)]}));
    let all = [one.clone(), two.clone(), three.clone()];

    let outcome = merge::merge_all(&all, Resolution::KeepExisting);
    let result = outcome.value.unwrap();
    assert_eq!(channel_names(&result), vec!["A", "Shared", "B", "C"]);
    assert_eq!(result.channels[1].rx_frequency.hz(), 5_000_000);
    assert_eq!(count_code(&outcome.diagnostics, Code::ExistingKept), 2);
    // The same as merging by hand.
    let (step, _) = merged(&one, &two, &options(Resolution::KeepExisting));
    let (by_hand, _) = merged(&step, &three, &options(Resolution::KeepExisting));
    assert_eq!(result, by_hand);

    let replaced = merge::merge_all(&all, Resolution::Replace).value.unwrap();
    assert_eq!(replaced.channels[1].rx_frequency.hz(), 7_000_000);
    let both = merge::merge_all(&all, Resolution::KeepBoth).value.unwrap();
    assert_eq!(
        channel_names(&both),
        vec!["A", "Shared", "B", "Shared 2", "C", "Shared 3"]
    );
    assert_consistent(&both);
}

#[test]
fn merge_all_of_nothing_or_one() {
    let outcome = merge::merge_all(&[], Resolution::KeepExisting);
    assert_eq!(outcome.value, Some(Codeplug::default()));
    assert!(outcome.diagnostics.is_empty());
    let one = import_fixture(OPENGD77);
    let outcome = merge::merge_all(std::slice::from_ref(&one), Resolution::KeepBoth);
    assert_eq!(outcome.value, Some(one));
    assert!(outcome.diagnostics.is_empty());
}

#[test]
fn merge_all_of_every_fixture() {
    let all: Vec<Codeplug> = (0..4).map(import_fixture).collect();
    for resolution in RESOLUTIONS {
        let result = merge::merge_all(&all, resolution).value.unwrap();
        assert_consistent(&result);
        assert_eq!(result.source.as_deref(), all[0].source.as_deref());
    }
}

// --- options JSON ----------------------------------------------------------------------------

#[test]
fn options_json_shape() {
    let options: MergeOptions = serde_json::from_value(json!({
        "default": "keep_both",
        "per_item": [{"kind": "channel", "id": "a", "resolution": "replace"},
                     {"kind": "zone", "id": "z", "resolution": "combine"}]
    }))
    .unwrap();
    assert_eq!(options.default, Resolution::KeepBoth);
    assert_eq!(options.per_item.len(), 2);
    assert_eq!(options.per_item[1].resolution, Resolution::Combine);
    assert_eq!(options.per_item[0].kind, ItemKind::Channel);
    let again: MergeOptions =
        serde_json::from_str(&serde_json::to_string(&options).unwrap()).unwrap();
    assert_eq!(again, options);
    // Everything is optional.
    let defaults: MergeOptions = serde_json::from_value(json!({})).unwrap();
    assert_eq!(defaults, MergeOptions::default());
    assert_eq!(defaults.default, Resolution::KeepExisting);
    let only_default: MergeOptions =
        serde_json::from_value(json!({"default": "keep_existing"})).unwrap();
    assert!(only_default.per_item.is_empty());
    for name in ["keep_existing", "keep_both", "replace", "combine"] {
        let r: Resolution = serde_json::from_value(json!(name)).unwrap();
        assert_eq!(serde_json::to_value(r).unwrap(), name);
    }
}

// --- sessions --------------------------------------------------------------------------------

#[test]
fn session_merge_is_one_undo_step() {
    let (base, incoming) = scenario();
    let mut session = Session::new(base.clone(), Bandplan::default_us());
    // An earlier edit, to see that exactly one step is undone.
    session
        .apply(&Edit::Set {
            kind: ItemKind::Channel,
            ids: vec![id("b")],
            field: "name".into(),
            value: "B renamed".into(),
        })
        .value
        .unwrap();
    let before = session.codeplug().clone();

    let outcome = session.merge(&incoming, &options(Resolution::KeepBoth));
    assert!(!outcome.has_errors(), "{:?}", outcome.diagnostics);
    let created = outcome.value.unwrap().created;
    let result = session.codeplug().clone();
    assert_consistent(&result);
    assert_eq!(channel_names(&result), vec!["A", "B renamed", "a 2", "C"]);
    // The ids of the added items: the renamed channel, "C", and the renamed zone.
    assert_eq!(created.len(), 3);
    for created in &created {
        let exists = result.channels.iter().any(|c| &c.id == created)
            || result.zones.iter().any(|z| &z.id == created);
        assert!(exists, "{created}");
    }
    assert_eq!(count_code(&outcome.diagnostics, Code::BothKept), 2);

    assert!(session.undo());
    assert_eq!(session.codeplug(), &before);
    assert!(session.redo());
    assert_eq!(session.codeplug(), &result);
    // Undo twice: the merge, then the earlier edit.
    assert!(session.undo());
    assert!(session.undo());
    assert_eq!(session.codeplug(), &base);
    assert!(!session.can_undo());
}

#[test]
fn session_merge_with_replace_and_combine_undoes_in_one_step() {
    let (base, incoming) = scenario();
    for resolution in [
        Resolution::Replace,
        Resolution::Combine,
        Resolution::KeepExisting,
    ] {
        let mut session = Session::new(base.clone(), Bandplan::default_us());
        let outcome = session.merge(&incoming, &options(resolution));
        assert!(outcome.value.is_some());
        assert!(session.can_undo());
        assert_ne!(session.codeplug(), &base, "{resolution:?}");
        assert!(session.undo());
        assert_eq!(session.codeplug(), &base, "{resolution:?}");
        assert!(!session.can_undo());
    }
}

#[test]
fn session_merge_keeps_the_view_in_step() {
    let (base, incoming) = scenario();
    let mut session = Session::new(base, Bandplan::default_us());
    let first = session.view_delta();
    assert_eq!(first.counts.channels, 2);
    session.merge(&incoming, &options(Resolution::KeepBoth));
    let delta = session.view_delta();
    assert_eq!(delta.counts.channels, 4);
    assert!(delta.kinds.contains_key(&ItemKind::Channel));
    assert!(
        session
            .validate()
            .iter()
            .all(|d| d.code != Code::DanglingReference)
    );
}

// --- performance -------------------------------------------------------------------------------

/// `n` channels that all have the name "Repeater", with distinct frequencies starting at
/// `start_khz`.
fn same_name_channels(n: usize, prefix: &str, start_khz: usize) -> Codeplug {
    let channels: Vec<Value> = (0..n)
        .map(|i| {
            let mhz = (start_khz + i * 5) as f64 / 1000.0;
            fm(&format!("{prefix}{i}"), "Repeater", mhz)
        })
        .collect();
    cp(json!({ "channels": channels }))
}

/// Merging many items that share a name must not be quadratic in copying. Run with
/// `cargo test -p plungle-core --release --test merge perf -- --ignored --nocapture`.
#[test]
#[ignore = "timing measurement, run by hand"]
fn perf_3000_channels_with_the_same_name_each_side() {
    use std::time::Instant;
    let n = 3000;
    let base = same_name_channels(n, "b", 400_000);
    let identical = same_name_channels(n, "i", 400_000);
    let different = same_name_channels(n, "d", 440_000);
    for (label, incoming, resolution) in [
        ("all identical", &identical, Resolution::KeepExisting),
        (
            "all different, keep existing",
            &different,
            Resolution::KeepExisting,
        ),
        ("all different, keep both", &different, Resolution::KeepBoth),
    ] {
        let t = Instant::now();
        let outcome = merge::merge(&base, incoming, &options(resolution));
        println!("{label:<30} {:?}", t.elapsed());
        assert!(outcome.value.is_some());
    }
    let t = Instant::now();
    let found = merge::conflicts(&base, &different);
    println!(
        "{:<30} {:?} ({} conflicts)",
        "conflicts()",
        t.elapsed(),
        found.len()
    );
}
