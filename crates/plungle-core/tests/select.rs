//! Tests of selections (`plungle_core::select`): every criterion and operator on the fixtures,
//! combinators, malformed selections, JSON, and `keep`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::*;
use plungle_core::bandplan::Bandplan;
use plungle_core::diagnostics::{Code, Diagnostic, ItemKind, Severity};
use plungle_core::edit::Session;
use plungle_core::model::{Channel, Codeplug, Mode};
use plungle_core::select::{self, Selection};
use plungle_core::values::{Power, Squelch, Timeout, Tone};
use serde_json::{Value, json};

// --- helpers ---------------------------------------------------------------------------------

fn sel(json: Value) -> Selection {
    serde_json::from_value(json).expect("valid selection JSON")
}

/// The ids selected, which must succeed.
fn eval(cp: &Codeplug, json: Value) -> Vec<String> {
    let outcome = select::evaluate(cp, &Bandplan::default_us(), &sel(json));
    assert!(
        !outcome.has_errors(),
        "unexpected errors: {:?}",
        outcome.diagnostics
    );
    outcome
        .value
        .expect("selection evaluates")
        .iter()
        .map(|i| i.to_string())
        .collect()
}

/// The diagnostics of a selection that must fail: no ids, every diagnostic an error with help.
fn eval_err(cp: &Codeplug, json: Value) -> Vec<Diagnostic> {
    let outcome = select::evaluate(cp, &Bandplan::default_us(), &sel(json));
    assert!(outcome.value.is_none(), "a bad selection selects nothing");
    let all: Vec<Diagnostic> = outcome.diagnostics.into_vec();
    assert!(!all.is_empty());
    for d in &all {
        assert_eq!(d.severity, Severity::Error, "{d}");
        assert!(!d.message.is_empty());
        assert!(d.help.is_some(), "{d} has no help");
    }
    all
}

fn codes(diags: &[Diagnostic]) -> Vec<Code> {
    diags.iter().map(|d| d.code).collect()
}

/// A selection of one field test.
fn test(kind: &str, field: &str, op: &str, value: Option<&str>) -> Value {
    let mut criterion = json!({"field": field, "op": op});
    if let Some(value) = value {
        criterion["value"] = json!(value);
    }
    json!({"kind": kind, "match": {"field": criterion}})
}

fn channel_test(field: &str, op: &str, value: Option<&str>) -> Value {
    test("channel", field, op, value)
}

/// Ids of the channels `wanted` is true for, in order.
fn expect(cp: &Codeplug, wanted: impl Fn(&Channel) -> bool) -> Vec<String> {
    cp.channels
        .iter()
        .filter(|c| wanted(c))
        .map(|c| c.id.to_string())
        .collect()
}

fn hz(c: &Channel) -> u64 {
    c.rx_frequency.hz()
}

fn fm_rx_tone(c: &Channel) -> Option<Tone> {
    match &c.mode {
        Mode::Fm(fm) => fm.rx_tone,
        _ => None,
    }
}

// --- field criteria by type ------------------------------------------------------------------

#[test]
fn text_fields() {
    let cp = import_fixture(OPENGD77);
    // `is` ignores case.
    assert_eq!(
        eval(&cp, channel_test("name", "is", Some("vhf simplex"))),
        vec!["vhf-simplex"]
    );
    let not_vhf = eval(&cp, channel_test("name", "is_not", Some("VHF Simplex")));
    assert_eq!(not_vhf.len(), cp.channels.len() - 1);
    assert!(!not_vhf.contains(&"vhf-simplex".to_string()));
    assert_eq!(
        eval(&cp, channel_test("name", "contains", Some("TONE"))),
        expect(&cp, |c| c.name.to_lowercase().contains("tone"))
    );
    assert_eq!(
        eval(&cp, channel_test("name", "contains", Some("tone"))).len(),
        6
    );
    // Names are never empty in the fixtures.
    assert_eq!(
        eval(&cp, channel_test("name", "not_empty", None)).len(),
        cp.channels.len()
    );
    assert!(eval(&cp, channel_test("name", "empty", None)).is_empty());
}

#[test]
fn wildcards_match_the_whole_text_ignoring_case() {
    let cp = import_fixture(OPENGD77);
    let names = |pattern: &str| eval(&cp, channel_test("name", "matches", Some(pattern)));
    assert_eq!(names("*simplex"), vec!["vhf-simplex", "uhf-simplex"]);
    assert_eq!(names("VHF SIMPLEX"), vec!["vhf-simplex"]);
    // Without wildcards the whole name must match.
    assert!(names("simplex").is_empty());
    assert!(names("VHF").is_empty());
    assert_eq!(names("*").len(), cp.channels.len());
    assert_eq!(
        names("???????????"),
        expect(&cp, |c| c.name.chars().count() == 11)
    );
    assert_eq!(names("a tone ?-?").len(), 4);
    // The star can swallow text and the rest must still match (backtracking).
    assert_eq!(names("*tone*-c"), vec!["a-tone-c-c", "a-tone-d-c"]);
    assert_eq!(names("a*e*c-c"), vec!["a-tone-c-c"]);
    assert!(names("").is_empty());
    assert_eq!(names("**frs**01*"), vec!["frs-01"]);
}

#[test]
fn frequency_fields_compare_numerically() {
    let cp = import_fixture(OPENGD77);
    // However it is typed, it is the same frequency.
    for typed in ["146.52", "146.520", "146.52 MHz", "146.5200"] {
        assert_eq!(
            eval(&cp, channel_test("rx_frequency", "is", Some(typed))),
            vec!["vhf-simplex"],
            "{typed}"
        );
    }
    assert_eq!(
        eval(&cp, channel_test("rx_frequency", "less", Some("146.52"))),
        expect(&cp, |c| hz(c) < 146_520_000)
    );
    assert_eq!(
        eval(&cp, channel_test("rx_frequency", "greater", Some("440"))),
        expect(&cp, |c| hz(c) > 440_000_000)
    );
    // Numeric, not textual: 99 < 100 < 146.
    assert_eq!(
        eval(&cp, channel_test("rx_frequency", "greater", Some("99"))).len(),
        cp.channels.len()
    );
    let mut between = channel_test("rx_frequency", "between", Some("145"));
    between["match"]["field"]["value2"] = json!("147");
    assert_eq!(
        eval(&cp, between),
        expect(&cp, |c| (145_000_000..=147_000_000).contains(&hz(c)))
    );
    assert_eq!(
        eval(&cp, channel_test("rx_frequency", "is_not", Some("146.52"))).len(),
        cp.channels.len() - 1
    );
    // Both ends are inclusive.
    let mut inclusive = channel_test("rx_frequency", "between", Some("146.52"));
    inclusive["match"]["field"]["value2"] = json!("146.52");
    assert_eq!(eval(&cp, inclusive), vec!["vhf-simplex"]);
}

#[test]
fn offset_and_tx_frequency() {
    let cp = import_fixture(CHIRP);
    let simplex = expect(&cp, |c| c.rx_frequency == c.tx_frequency);
    assert!(!simplex.is_empty() && simplex.len() < cp.channels.len());
    assert_eq!(eval(&cp, channel_test("offset", "is", Some("0"))), simplex);
    assert_eq!(
        eval(&cp, channel_test("offset", "greater", Some("0"))),
        expect(&cp, |c| c.tx_frequency > c.rx_frequency)
    );
    assert_eq!(
        eval(&cp, channel_test("offset", "less", Some("-0.1"))),
        expect(&cp, |c| c.tx_frequency.hz() + 100_000 < c.rx_frequency.hz())
    );
    assert_eq!(
        eval(&cp, channel_test("tx_frequency", "is", Some("146.52"))),
        expect(&cp, |c| c.tx_frequency.hz() == 146_520_000)
    );
}

#[test]
fn tone_fields_compare_by_value() {
    let cp = import_fixture(OPENGD77);
    let with_tone = expect(&cp, |c| fm_rx_tone(c).is_some());
    assert!(!with_tone.is_empty());
    assert_eq!(
        eval(&cp, channel_test("rx_tone", "not_empty", None)),
        with_tone
    );
    // No tone, and DMR channels (n/a) count as empty.
    assert_eq!(
        eval(&cp, channel_test("rx_tone", "empty", None)),
        expect(&cp, |c| fm_rx_tone(c).is_none())
    );
    // 100 and 100.0 are the same CTCSS tone.
    let ctcss = expect(
        &cp,
        |c| matches!(fm_rx_tone(c), Some(Tone::Ctcss(t)) if t.format_hz() == "100.0"),
    );
    for typed in ["100", "100.0", "100 Hz"] {
        assert_eq!(
            eval(&cp, channel_test("rx_tone", "is", Some(typed))),
            ctcss,
            "{typed}"
        );
    }
    let dcs = expect(&cp, |c| matches!(fm_rx_tone(c), Some(Tone::Dcs(_))));
    assert!(!dcs.is_empty());
    assert_eq!(
        eval(&cp, channel_test("rx_tone", "contains", Some("d"))),
        dcs
    );
    assert_eq!(
        eval(&cp, channel_test("rx_tone", "matches", Some("D???N"))),
        expect(
            &cp,
            |c| matches!(fm_rx_tone(c), Some(Tone::Dcs(d)) if d.format().ends_with('N'))
        )
    );
    // An empty value means "no tone".
    assert_eq!(
        eval(&cp, channel_test("rx_tone", "is", Some("none"))),
        expect(&cp, |c| matches!(c.mode, Mode::Fm(_))
            && fm_rx_tone(c).is_none())
    );
}

#[test]
fn enum_and_bool_fields() {
    let cp = import_fixture(OPENGD77);
    let dmr = expect(&cp, |c| matches!(c.mode, Mode::Dmr(_)));
    assert_eq!(dmr.len(), 5);
    assert_eq!(eval(&cp, channel_test("mode", "is", Some("dmr"))), dmr);
    assert_eq!(eval(&cp, channel_test("mode", "is", Some("DMR"))), dmr);
    assert_eq!(
        eval(&cp, channel_test("mode", "is_not", Some("dmr"))).len(),
        13
    );
    // Contains and matches test the label shown in the grid.
    assert_eq!(eval(&cp, channel_test("mode", "contains", Some("dm"))), dmr);
    assert_eq!(eval(&cp, channel_test("mode", "matches", Some("D?R"))), dmr);
    // Bandwidth only exists on FM channels: DMR channels never match `is`, always `is_not`.
    let narrow = eval(&cp, channel_test("bandwidth", "is", Some("12.5")));
    assert!(narrow.iter().all(|id| !dmr.contains(id)));
    let not_narrow = eval(&cp, channel_test("bandwidth", "is_not", Some("12.5 kHz")));
    assert!(dmr.iter().all(|id| not_narrow.contains(id)));
    assert_eq!(narrow.len() + not_narrow.len(), cp.channels.len());
    assert_eq!(
        eval(&cp, channel_test("rx_only", "is", Some("yes"))),
        expect(&cp, |c| c.rx_only)
    );
    assert_eq!(
        eval(&cp, channel_test("rx_only", "is", Some("no"))),
        expect(&cp, |c| !c.rx_only)
    );
    assert_eq!(
        eval(&cp, channel_test("rx_only", "is_not", Some("true"))),
        expect(&cp, |c| !c.rx_only)
    );
    assert_eq!(
        eval(&cp, channel_test("tx_permit", "is", Some("always"))).len(),
        cp.channels.len()
    );
    assert_eq!(
        eval(&cp, channel_test("timeslot", "is", Some("slot 2"))),
        expect(
            &cp,
            |c| matches!(&c.mode, Mode::Dmr(d) if u8::from(d.timeslot) == 2)
        )
    );
}

#[test]
fn numeric_fields() {
    let cp = import_fixture(OPENGD77);
    let color_code = |c: &Channel| match &c.mode {
        Mode::Dmr(d) => Some(d.color_code.value()),
        _ => None,
    };
    assert_eq!(
        eval(&cp, channel_test("color_code", "is", Some("1"))),
        expect(&cp, |c| color_code(c) == Some(1))
    );
    assert_eq!(
        eval(&cp, channel_test("color_code", "greater", Some("1"))),
        expect(&cp, |c| color_code(c).is_some_and(|n| n > 1))
    );
    assert_eq!(
        eval(&cp, channel_test("color_code", "less", Some("15"))),
        expect(&cp, |c| color_code(c).is_some_and(|n| n < 15))
    );
    let mut between = channel_test("color_code", "between", Some("2"));
    between["match"]["field"]["value2"] = json!("15");
    assert_eq!(
        eval(&cp, between),
        expect(&cp, |c| color_code(c).is_some_and(|n| n >= 2))
    );
    // Talkgroup numbers.
    let tg = test("talkgroup", "number", "greater", Some("100"));
    let expected: Vec<String> = cp
        .talkgroups
        .iter()
        .filter(|t| t.number.value() > 100)
        .map(|t| t.id.to_string())
        .collect();
    assert!(!expected.is_empty());
    assert_eq!(eval(&cp, tg), expected);
    assert_eq!(
        eval(&cp, test("talkgroup", "number", "is", Some("91"))),
        vec!["bm-world"]
    );
}

#[test]
fn power_timeout_and_squelch_order_only_actual_numbers() {
    let cp = import_fixture(OPENGD77);
    let mw = |c: &Channel| match c.power {
        Power::Milliwatts(n) => Some(n),
        Power::Default => None,
    };
    assert_eq!(
        eval(&cp, channel_test("power", "is", Some("default"))),
        expect(&cp, |c| c.power == Power::Default)
    );
    assert_eq!(
        eval(&cp, channel_test("power", "is", Some("500 mW"))),
        expect(&cp, |c| mw(c) == Some(500))
    );
    assert_eq!(
        eval(&cp, channel_test("power", "is", Some("0.5"))),
        expect(&cp, |c| mw(c) == Some(500))
    );
    // "default" is not a number, so it is not "greater than 0.1 W" or "less than 5 W".
    assert_eq!(
        eval(&cp, channel_test("power", "greater", Some("0.1"))),
        expect(&cp, |c| mw(c).is_some_and(|n| n > 100))
    );
    assert_eq!(
        eval(&cp, channel_test("power", "less", Some("5"))),
        expect(&cp, |c| mw(c).is_some_and(|n| n < 5000))
    );
    // Timeout: "off", seconds.
    assert_eq!(
        eval(&cp, channel_test("tx_timeout", "is", Some("off"))),
        expect(&cp, |c| c.tx_timeout == Timeout::Off)
    );
    assert_eq!(
        eval(&cp, channel_test("tx_timeout", "greater", Some("60"))),
        expect(
            &cp,
            |c| matches!(c.tx_timeout, Timeout::Seconds(s) if s > 60)
        )
    );
    // Squelch.
    let squelch = |c: &Channel| match &c.mode {
        Mode::Fm(fm) => Some(fm.squelch),
        _ => None,
    };
    assert_eq!(
        eval(&cp, channel_test("squelch", "is", Some("15"))),
        expect(&cp, |c| squelch(c) == Some(Squelch::Percent(15)))
    );
    assert_eq!(
        eval(&cp, channel_test("squelch", "less", Some("20"))),
        expect(
            &cp,
            |c| matches!(squelch(c), Some(Squelch::Percent(p)) if p < 20)
        )
    );
}

#[test]
fn reference_fields_use_ids_and_names() {
    let cp = import_fixture(OPENGD77);
    let talkgroup = |c: &Channel| match &c.mode {
        Mode::Dmr(d) => d.talkgroup.as_ref().map(|t| t.to_string()),
        _ => None,
    };
    let with_bm = expect(&cp, |c| talkgroup(c).as_deref() == Some("bm-world"));
    assert!(!with_bm.is_empty());
    // By id, or by the name when only one item has it.
    assert_eq!(
        eval(&cp, channel_test("talkgroup", "is", Some("bm-world"))),
        with_bm
    );
    assert_eq!(
        eval(&cp, channel_test("talkgroup", "is", Some("BM World"))),
        with_bm
    );
    // Contains and matches test the referenced item's name.
    assert_eq!(
        eval(&cp, channel_test("talkgroup", "contains", Some("world"))),
        with_bm
    );
    assert_eq!(
        eval(&cp, channel_test("talkgroup", "matches", Some("bm *"))),
        expect(&cp, |c| talkgroup(c).is_some_and(|t| t.starts_with("bm-")))
    );
    assert_eq!(
        eval(&cp, channel_test("talkgroup", "empty", None)),
        expect(&cp, |c| talkgroup(c).is_none())
    );
    assert_eq!(
        eval(&cp, channel_test("talkgroup", "not_empty", None)),
        expect(&cp, |c| talkgroup(c).is_some())
    );
    assert_eq!(
        eval(
            &cp,
            channel_test("talkgroup_list", "contains", Some("brand"))
        ),
        expect(
            &cp,
            |c| matches!(&c.mode, Mode::Dmr(d) if d.talkgroup_list.as_ref().is_some_and(|l| l.as_str() == "brandmeister"))
        )
    );
    // Scan lists on an Anytone codeplug.
    let anytone = import_fixture(ANYTONE);
    let scanning = expect(&anytone, |c| {
        c.scan
            .scan_list
            .as_ref()
            .is_some_and(|s| s.as_str() == "vhf")
    });
    assert_eq!(
        eval(&anytone, channel_test("scan_list", "is", Some("vhf"))),
        scanning
    );
    assert_eq!(
        eval(&anytone, channel_test("radio_id", "not_empty", None)),
        expect(
            &anytone,
            |c| matches!(&c.mode, Mode::Dmr(d) if d.radio_id.is_some())
        )
    );
}

#[test]
fn derived_fields() {
    let cp = import_fixture(ANYTONE);
    assert_eq!(
        eval(&cp, channel_test("zones", "contains", Some("frs"))),
        vec!["frs-01-narrow"]
    );
    assert_eq!(
        eval(&cp, channel_test("zones", "is", Some("VHF"))),
        cp.zones[0]
            .channels
            .iter()
            .map(|c| c.to_string())
            .collect::<Vec<_>>()
    );
    let in_zone: usize = cp.zones.iter().map(|z| z.channels.len()).sum();
    assert_eq!(
        eval(&cp, channel_test("zones", "empty", None)).len(),
        cp.channels.len() - in_zone
    );
    // Counts on zones and talkgroups.
    assert_eq!(
        eval(&cp, test("zone", "members", "greater", Some("1"))),
        vec!["vhf", "simplex"]
    );
    assert_eq!(
        eval(&cp, test("zone", "members", "is", Some("1"))),
        vec!["frs"]
    );
    let unused = eval(&cp, test("talkgroup", "used_by", "is", Some("0")));
    let used = eval(&cp, test("talkgroup", "used_by", "greater", Some("0")));
    assert_eq!(unused.len() + used.len(), cp.talkgroups.len());
    assert!(!used.is_empty());
}

#[test]
fn other_kinds_of_item() {
    let cp = import_fixture(OPENGD77);
    assert_eq!(
        eval(&cp, test("zone", "name", "matches", Some("*S*"))),
        vec!["simplex", "frs"]
    );
    let private = eval(&cp, test("talkgroup", "call_type", "is", Some("private")));
    assert_eq!(
        private,
        cp.talkgroups
            .iter()
            .filter(|t| t.call_type == plungle_core::model::CallType::Private)
            .map(|t| t.id.to_string())
            .collect::<Vec<_>>()
    );
    assert_eq!(
        eval(&cp, test("talkgroup_list", "members", "is", Some("3"))).len(),
        2
    );
    assert_eq!(
        eval(&cp, test("talkgroup", "alert", "is", Some("no"))).len()
            + eval(&cp, test("talkgroup", "alert", "is", Some("yes"))).len(),
        cp.talkgroups.len()
    );
    let rmham = import_fixture(RMHAM);
    assert_eq!(
        eval(&rmham, test("radio_id", "number", "is", Some("12345"))),
        vec!["rmham-sample"]
    );
    assert_eq!(
        eval(
            &rmham,
            test("scan_list", "name", "contains", Some("central"))
        ),
        vec!["rmham-central"]
    );
}

#[test]
fn a_field_that_does_not_apply_counts_as_empty() {
    let cp = import_fixture(OPENGD77);
    let dmr = expect(&cp, |c| matches!(c.mode, Mode::Dmr(_)));
    let fm = expect(&cp, |c| !matches!(c.mode, Mode::Dmr(_)));
    // Color code exists only on DMR channels.
    let empty = eval(&cp, channel_test("color_code", "empty", None));
    assert_eq!(empty, fm);
    assert_eq!(
        eval(&cp, channel_test("color_code", "not_empty", None)),
        dmr
    );
    // Tests that compare never match an FM channel...
    for (op, value) in [("is", "1"), ("less", "15"), ("greater", "0")] {
        let found = eval(&cp, channel_test("color_code", op, Some(value)));
        assert!(
            found.iter().all(|id| !fm.contains(id)),
            "{op} matched an FM channel"
        );
    }
    // ...but `is_not` is the opposite of `is`, so it does.
    let not_one = eval(&cp, channel_test("color_code", "is_not", Some("1")));
    assert!(fm.iter().all(|id| not_one.contains(id)));
    assert_eq!(
        not_one.len() + eval(&cp, channel_test("color_code", "is", Some("1"))).len(),
        cp.channels.len()
    );
}

// --- position, band, membership --------------------------------------------------------------

#[test]
fn position_ranges_count_from_one() {
    let cp = import_fixture(OPENGD77);
    let range = |from: usize, to: usize| {
        eval(
            &cp,
            json!({"kind": "channel", "match": {"position": {"from": from, "to": to}}}),
        )
    };
    let first_three: Vec<String> = cp
        .channels
        .iter()
        .take(3)
        .map(|c| c.id.to_string())
        .collect();
    assert_eq!(range(1, 3), first_three);
    assert_eq!(range(2, 2), vec![cp.channels[1].id.to_string()]);
    assert_eq!(range(1, 1000).len(), cp.channels.len());
    assert_eq!(range(18, 100), vec![cp.channels[17].id.to_string()]);
    assert!(range(19, 100).is_empty());
    // The position in the codeplug, whatever else is tested.
    let selection = json!({"kind": "channel", "match": {"all": [
        {"position": {"from": 1, "to": 3}},
        {"field": {"field": "name", "op": "contains", "value": "simplex"}}]}});
    assert_eq!(eval(&cp, selection), vec!["vhf-simplex", "uhf-simplex"]);
    let zones = json!({"kind": "zone", "match": {"position": {"from": 2, "to": 3}}});
    assert_eq!(eval(&cp, zones), vec!["digital", "frs"]);
}

#[test]
fn band_matches_receive_frequency_by_name() {
    let cp = import_fixture(CHIRP);
    let band = |name: &str| eval(&cp, json!({"kind": "channel", "match": {"band": name}}));
    let in_range = |low: u64, high: u64| expect(&cp, |c| (low..=high).contains(&hz(c)));
    assert_eq!(band("Amateur 2m"), in_range(144_000_000, 148_000_000));
    assert_eq!(band("Amateur 70cm"), in_range(420_000_000, 450_000_000));
    // Case and surrounding spaces don't matter.
    assert_eq!(band("  amateur 2M "), band("Amateur 2m"));
    assert_eq!(band("Amateur 10m"), vec!["10m-simplex", "10m-repeater"]);
    assert!(band("Amateur 2m").len() >= 5);
    // A user's bandplan decides what a band is.
    let mut bandplan = Bandplan::default_us();
    bandplan.bands.retain(|b| b.name == "Amateur 6m");
    let session = Session::new(cp.clone(), bandplan);
    let outcome = session.select(&sel(
        json!({"kind": "channel", "match": {"band": "Amateur 6m"}}),
    ));
    assert_eq!(outcome.value.unwrap().len(), 2, "{:?}", outcome.diagnostics);
    let outcome = session.select(&sel(
        json!({"kind": "channel", "match": {"band": "Amateur 2m"}}),
    ));
    assert!(outcome.value.is_none() && outcome.has_errors());
}

#[test]
fn membership_in_zones_scan_lists_and_talkgroup_lists() {
    let cp = import_fixture(ANYTONE);
    let member_of = |kind: &str, id: Option<&str>| {
        let mut m = json!({"kind": kind});
        if let Some(id) = id {
            m["id"] = json!(id);
        }
        json!({"kind": "channel", "match": {"member_of": m}})
    };
    let ids_of = |channels: &[plungle_core::model::Id]| -> Vec<String> {
        // In codeplug order, not list order.
        expect(&cp, |c| channels.contains(&c.id))
    };
    assert_eq!(
        eval(&cp, member_of("zone", Some("vhf"))),
        ids_of(&cp.zones[0].channels)
    );
    assert_eq!(
        eval(&cp, member_of("scan_list", Some("frs"))),
        vec!["frs-01-narrow"]
    );
    // Without an id: in any list of the kind.
    let in_any_zone: Vec<_> = cp.zones.iter().flat_map(|z| z.channels.clone()).collect();
    assert_eq!(eval(&cp, member_of("zone", None)), ids_of(&in_any_zone));
    // Talkgroups in talkgroup lists.
    let tg = |id: Option<&str>| {
        let mut m = json!({"kind": "talkgroup_list"});
        if let Some(id) = id {
            m["id"] = json!(id);
        }
        eval(&cp, json!({"kind": "talkgroup", "match": {"member_of": m}}))
    };
    let list = cp
        .talkgroup_lists
        .iter()
        .find(|l| l.id.as_str() == "brandmeister")
        .unwrap();
    assert_eq!(tg(Some("brandmeister")).len(), list.talkgroups.len());
    let in_any: std::collections::HashSet<_> = cp
        .talkgroup_lists
        .iter()
        .flat_map(|l| l.talkgroups.iter())
        .collect();
    assert_eq!(tg(None).len(), in_any.len());
}

// --- combinators and JSON --------------------------------------------------------------------

#[test]
fn combinators() {
    let cp = import_fixture(ANYTONE);
    let dmr = json!({"field": {"field": "mode", "op": "is", "value": "dmr"}});
    let uhf = json!({"band": "Amateur 70cm"});
    let in_vhf_zone = json!({"member_of": {"kind": "zone", "id": "vhf"}});
    let run = |criterion: Value| eval(&cp, json!({"kind": "channel", "match": criterion}));
    let is_dmr = |c: &Channel| matches!(c.mode, Mode::Dmr(_));
    let is_uhf = |c: &Channel| (420_000_000..=450_000_000).contains(&hz(c));
    let in_zone = |c: &Channel| cp.zones[0].channels.contains(&c.id);

    assert_eq!(
        run(json!({"all": [dmr, uhf]})),
        expect(&cp, |c| is_dmr(c) && is_uhf(c))
    );
    assert_eq!(
        run(json!({"any": [dmr, uhf]})),
        expect(&cp, |c| is_dmr(c) || is_uhf(c))
    );
    assert_eq!(run(json!({"not": dmr})), expect(&cp, |c| !is_dmr(c)));
    assert_eq!(
        run(json!({"all": [dmr, uhf, {"not": in_vhf_zone}]})),
        expect(&cp, |c| is_dmr(c) && is_uhf(c) && !in_zone(c))
    );
    assert_eq!(
        run(json!({"not": {"any": [dmr, {"not": uhf}]}})),
        expect(&cp, |c| !is_dmr(c) && is_uhf(c))
    );
    // An empty `all` matches everything, an empty `any` nothing.
    assert_eq!(run(json!({"all": []})).len(), cp.channels.len());
    assert!(run(json!({"any": []})).is_empty());
    assert!(run(json!({"not": {"all": []}})).is_empty());
    // The same thing selected twice finds the same items.
    assert_eq!(run(json!({"all": [dmr, dmr]})), run(dmr.clone()));
}

#[test]
fn the_example_selection_round_trips_and_selects() {
    let json = json!({"kind": "channel", "match": {"all": [
        {"field": {"field": "mode", "op": "is", "value": "dmr"}},
        {"band": "Amateur 70cm"},
        {"not": {"member_of": {"kind": "zone", "id": "vhf"}}}]}});
    let selection = sel(json.clone());
    assert_eq!(selection.kind, ItemKind::Channel);
    assert_eq!(serde_json::to_value(&selection).unwrap(), json);
    let text = serde_json::to_string(&selection).unwrap();
    assert_eq!(serde_json::from_str::<Selection>(&text).unwrap(), selection);

    let cp = import_fixture(ANYTONE);
    let found = eval(&cp, json);
    assert_eq!(
        found,
        expect(&cp, |c| matches!(c.mode, Mode::Dmr(_))
            && (420_000_000..=450_000_000).contains(&hz(c))
            && !cp.zones[0].channels.contains(&c.id))
    );
    assert_eq!(found.len(), 5);
}

#[test]
fn every_criterion_and_operator_round_trips_through_json() {
    let json = json!({"kind": "talkgroup", "match": {"any": [
        {"position": {"from": 1, "to": 4}},
        {"member_of": {"kind": "talkgroup_list", "id": null}},
        {"field": {"field": "number", "op": "between", "value": "1", "value2": "9"}},
        {"field": {"field": "name", "op": "not_empty"}},
        {"not": {"field": {"field": "name", "op": "matches", "value": "a*"}}}]}});
    let selection = sel(json);
    let again: Selection =
        serde_json::from_str(&serde_json::to_string(&selection).unwrap()).unwrap();
    assert_eq!(again, selection);
    for op in [
        "is",
        "is_not",
        "contains",
        "matches",
        "less",
        "greater",
        "between",
        "empty",
        "not_empty",
    ] {
        let criterion: select::FieldCriterion =
            serde_json::from_value(json!({"field": "name", "op": op})).unwrap();
        assert_eq!(serde_json::to_value(&criterion).unwrap()["op"], op);
    }
}

#[test]
fn json_with_unknown_keys_or_operators_is_rejected() {
    for bad in [
        json!({"kind": "channel", "match": {"field": {"field": "name", "op": "nope"}}}),
        json!({"kind": "channel", "match": {"field": {"field": "name", "op": "is", "valu": "x"}}}),
        json!({"kind": "channel", "match": {"colour": "red"}}),
        json!({"kind": "channel", "match": {"all": []}, "extra": 1}),
        json!({"kind": "wombat", "match": {"all": []}}),
        json!({"kind": "channel"}),
    ] {
        assert!(
            serde_json::from_value::<Selection>(bad.clone()).is_err(),
            "{bad}"
        );
    }
}

// --- malformed selections --------------------------------------------------------------------

#[test]
fn unknown_field_is_q0001_and_lists_the_fields() {
    let cp = import_fixture(OPENGD77);
    let d = eval_err(&cp, channel_test("frequency", "is", Some("1")));
    assert_eq!(codes(&d), vec![Code::UnknownSelectField]);
    assert_eq!(d[0].code.id(), "Q0001");
    assert!(d[0].help.as_ref().unwrap().contains("rx_frequency"));
    assert_eq!(d[0].location.field.as_deref(), Some("frequency"));
    // A field of another kind.
    let d = eval_err(&cp, test("zone", "rx_frequency", "is", Some("1")));
    assert_eq!(codes(&d), vec![Code::UnknownSelectField]);
}

#[test]
fn operators_must_fit_the_field_type_q0002() {
    let cp = import_fixture(OPENGD77);
    for (kind, field, op) in [
        ("channel", "name", "less"),
        ("channel", "name", "between"),
        ("channel", "rx_only", "contains"),
        ("channel", "rx_only", "greater"),
        ("channel", "rx_tone", "less"),
        ("channel", "mode", "greater"),
        ("channel", "talkgroup", "between"),
        ("channel", "rx_frequency", "contains"),
        ("channel", "rx_frequency", "matches"),
        ("channel", "zones", "less"),
        ("zone", "members", "contains"),
    ] {
        let d = eval_err(&cp, test(kind, field, op, Some("1")));
        assert_eq!(codes(&d), vec![Code::OperatorNotAllowed], "{field} {op}");
        assert!(d[0].help.as_ref().unwrap().contains("is"));
    }
}

#[test]
fn missing_and_unparseable_values_are_q0003() {
    let cp = import_fixture(OPENGD77);
    let mut cases = vec![
        // Missing.
        channel_test("name", "is", None),
        channel_test("name", "contains", None),
        channel_test("rx_frequency", "less", None),
        // Not understood, with the editor's explanation.
        channel_test("rx_frequency", "is", Some("abc")),
        channel_test("rx_frequency", "less", Some("-5")),
        channel_test("rx_tone", "is", Some("abc")),
        channel_test("mode", "is", Some("analog")),
        channel_test("rx_only", "is", Some("maybe")),
        channel_test("color_code", "is", Some("16")),
        channel_test("power", "is", Some("lots")),
        channel_test("talkgroup", "is", Some("no-such-talkgroup")),
        test("zone", "members", "is", Some("many")),
        // Less, greater, and between need a number.
        channel_test("power", "less", Some("default")),
        channel_test("tx_timeout", "greater", Some("off")),
    ];
    // `between` needs both ends in order.
    let mut one_end = channel_test("rx_frequency", "between", Some("145"));
    cases.push(one_end.clone());
    one_end["match"]["field"]["value2"] = json!("144");
    cases.push(one_end);
    for case in cases {
        let d = eval_err(&cp, case.clone());
        assert_eq!(codes(&d), vec![Code::BadSelectValue], "{case}");
        assert_eq!(d[0].code.id(), "Q0003");
        assert!(d[0].location.field.is_some());
    }
    // The message says what is wrong with the value, like the editor.
    let d = eval_err(&cp, channel_test("rx_frequency", "is", Some("abc")));
    assert!(d[0].message.contains("abc"), "{}", d[0].message);
}

#[test]
fn unknown_band_is_q0004() {
    let cp = import_fixture(OPENGD77);
    let d = eval_err(
        &cp,
        json!({"kind": "channel", "match": {"band": "Amateur 8m"}}),
    );
    assert_eq!(codes(&d), vec![Code::UnknownBand]);
    assert!(d[0].help.as_ref().unwrap().contains("Amateur 2m"));
}

#[test]
fn criteria_that_do_not_fit_the_kind_are_q0005() {
    let cp = import_fixture(OPENGD77);
    for case in [
        // Bands are for channels.
        json!({"kind": "zone", "match": {"band": "Amateur 2m"}}),
        // Channels are in zones and scan lists, talkgroups in talkgroup lists.
        json!({"kind": "channel", "match": {"member_of": {"kind": "talkgroup_list"}}}),
        json!({"kind": "channel", "match": {"member_of": {"kind": "channel"}}}),
        json!({"kind": "talkgroup", "match": {"member_of": {"kind": "zone"}}}),
        json!({"kind": "zone", "match": {"member_of": {"kind": "zone"}}}),
        // Bands cannot be selected.
        json!({"kind": "band", "match": {"all": []}}),
    ] {
        let d = eval_err(&cp, case.clone());
        assert_eq!(codes(&d), vec![Code::CriterionNotForKind], "{case}");
        assert_eq!(d[0].code.id(), "Q0005");
    }
}

#[test]
fn unknown_group_is_q0006() {
    let cp = import_fixture(OPENGD77);
    let d = eval_err(
        &cp,
        json!({"kind": "channel", "match": {"member_of": {"kind": "zone", "id": "nowhere"}}}),
    );
    assert_eq!(codes(&d), vec![Code::UnknownGroup]);
    assert!(d[0].message.contains("nowhere"));
    // The id must be of the right kind of group.
    let d = eval_err(
        &cp,
        json!({"kind": "channel", "match": {"member_of": {"kind": "scan_list", "id": "simplex"}}}),
    );
    assert_eq!(codes(&d), vec![Code::UnknownGroup]);
}

#[test]
fn bad_positions_are_q0007() {
    let cp = import_fixture(OPENGD77);
    for (from, to) in [(0, 5), (5, 4), (0, 0)] {
        let d = eval_err(
            &cp,
            json!({"kind": "channel", "match": {"position": {"from": from, "to": to}}}),
        );
        assert_eq!(codes(&d), vec![Code::InvalidPosition], "{from}-{to}");
    }
}

#[test]
fn every_problem_is_reported_not_just_the_first() {
    let cp = import_fixture(OPENGD77);
    let d = eval_err(
        &cp,
        json!({"kind": "channel", "match": {"all": [
            {"field": {"field": "nope", "op": "is", "value": "1"}},
            {"any": [
                {"band": "Amateur 8m"},
                {"position": {"from": 0, "to": 1}},
                {"not": {"field": {"field": "name", "op": "less", "value": "a"}}}]},
            {"field": {"field": "rx_frequency", "op": "is", "value": "x"}}]}}),
    );
    assert_eq!(
        codes(&d),
        vec![
            Code::UnknownSelectField,
            Code::UnknownBand,
            Code::InvalidPosition,
            Code::OperatorNotAllowed,
            Code::BadSelectValue
        ]
    );
}

// --- keep ------------------------------------------------------------------------------------

fn keep(cp: &Codeplug, json: Value) -> plungle_core::Outcome<Codeplug> {
    select::keep(cp, &Bandplan::default_us(), &sel(json))
}

#[test]
fn keep_removes_the_rest_and_reports_broken_references() {
    let cp = import_fixture(ANYTONE);
    let outcome = keep(&cp, channel_test("mode", "is", Some("dmr")));
    assert!(!outcome.has_errors(), "{:?}", outcome.diagnostics);
    let kept = outcome.value.unwrap();
    assert_eq!(kept.channels.len(), 6);
    assert!(kept.channels.iter().all(|c| matches!(c.mode, Mode::Dmr(_))));
    assert_consistent(&kept);
    // Other kinds are untouched, but zones and scan lists lost their other channels.
    assert_eq!(kept.zones.len(), cp.zones.len());
    assert_eq!(kept.talkgroups, cp.talkgroups);
    let vhf = kept.zones.iter().find(|z| z.id.as_str() == "vhf").unwrap();
    assert_eq!(vhf.channels, ids(&["vhf-dig-rep-c1s1"]));
    // The channel order is kept.
    let order: Vec<_> = kept.channels.iter().map(|c| c.id.clone()).collect();
    let expected: Vec<_> = cp
        .channels
        .iter()
        .filter(|c| matches!(c.mode, Mode::Dmr(_)))
        .map(|c| c.id.clone())
        .collect();
    assert_eq!(order, expected);

    let diags = outcome.diagnostics.into_vec();
    let broken: Vec<_> = diags
        .iter()
        .filter(|d| d.code == Code::SelectionReferencesRemoved)
        .collect();
    // One for each zone and scan list that lost channels (all six).
    assert_eq!(broken.len(), 6, "{diags:#?}");
    for d in &broken {
        assert_eq!(d.severity, Severity::Warning);
        assert!(d.help.is_some() && d.location.item.is_some());
        assert!(
            d.message.contains("left out by the selection"),
            "{}",
            d.message
        );
        assert!(!d.message.contains("Undo"), "{}", d.message);
    }
    let summary: Vec<_> = diags
        .iter()
        .filter(|d| d.code == Code::SelectionKept)
        .collect();
    assert_eq!(summary.len(), 1);
    assert_eq!(summary[0].severity, Severity::Info);
    assert!(
        summary[0].message.contains("6 of 19"),
        "{}",
        summary[0].message
    );
}

#[test]
fn keep_clears_the_references_of_removed_talkgroups_scan_lists_and_radio_ids() {
    let cp = import_fixture(ANYTONE);
    // Keep one talkgroup: channels using the others lose their talkgroup.
    let kept = keep(&cp, test("talkgroup", "name", "is", Some("Contact 1")))
        .value
        .unwrap();
    assert_eq!(kept.talkgroups.len(), 1);
    assert_consistent(&kept);
    let outcome = keep(&cp, test("talkgroup", "name", "is", Some("Contact 1")));
    assert!(
        outcome
            .diagnostics
            .iter()
            .any(|d| d.code == Code::SelectionReferencesRemoved
                && d.location.field.as_deref() == Some("talkgroup"))
    );

    // No scan lists kept: channels have none left.
    let kept = keep(&cp, test("scan_list", "name", "is", Some("nothing")))
        .value
        .unwrap();
    assert!(kept.scan_lists.is_empty());
    assert!(kept.channels.iter().all(|c| c.scan.scan_list.is_none()));
    assert_consistent(&kept);

    let kept = keep(&cp, test("radio_id", "number", "is", Some("9876")))
        .value
        .unwrap();
    assert_eq!(kept.radio_ids.len(), 1);
    assert_consistent(&kept);

    // Zones and talkgroup lists.
    let kept = keep(&cp, test("zone", "name", "is", Some("frs")))
        .value
        .unwrap();
    assert_eq!(kept.zones.len(), 1);
    assert_consistent(&kept);
    let kept = keep(
        &cp,
        test("talkgroup_list", "name", "contains", Some("brand")),
    )
    .value
    .unwrap();
    assert_eq!(kept.talkgroup_lists.len(), 1);
    assert_consistent(&kept);
}

#[test]
fn used_by_counts_channels_for_scan_lists_and_talkgroup_lists() {
    let cp = import_fixture(ANYTONE);
    let scan_uses = |id: &str| {
        cp.channels
            .iter()
            .filter(|c| c.scan.scan_list.as_ref().is_some_and(|s| s.as_str() == id))
            .count()
    };
    let list_uses = |id: &str| {
        cp.channels
            .iter()
            .filter(|c| matches!(&c.mode, Mode::Dmr(d) if d.talkgroup_list.as_ref().is_some_and(|l| l.as_str() == id)))
            .count()
    };
    for list in &cp.scan_lists {
        let wanted = scan_uses(list.id.as_str()).to_string();
        let matched = eval(&cp, test("scan_list", "used_by", "is", Some(&wanted)));
        assert!(matched.contains(&list.id.to_string()), "{}", list.id);
    }
    for list in &cp.talkgroup_lists {
        let wanted = list_uses(list.id.as_str()).to_string();
        let matched = eval(&cp, test("talkgroup_list", "used_by", "is", Some(&wanted)));
        assert!(matched.contains(&list.id.to_string()), "{}", list.id);
    }
    // The fixture has both used and unused lists, so the test is not vacuous.
    assert!(!eval(&cp, test("scan_list", "used_by", "greater", Some("0"))).is_empty());
    assert!(!eval(&cp, test("talkgroup_list", "used_by", "greater", Some("0"))).is_empty());
}

/// The legacy `c:1-5 auto` filter: keep channels 1-5, then only the lists they use.
#[test]
fn keeping_channels_then_only_the_lists_they_use() {
    let cp = import_fixture(ANYTONE);
    let kept = keep(
        &cp,
        json!({"kind": "channel", "match": {"position": {"from": 1, "to": 5}}}),
    )
    .value
    .unwrap();
    let used = json!({"field": {"field": "used_by", "op": "greater", "value": "0"}});
    let kept = keep(&kept, json!({"kind": "scan_list", "match": used}))
        .value
        .unwrap();
    let kept = keep(&kept, json!({"kind": "talkgroup_list", "match": used}))
        .value
        .unwrap();
    assert_consistent(&kept);
    assert_eq!(kept.channels.len(), 5);
    assert!(kept.scan_lists.len() < cp.scan_lists.len());
    assert!(kept.talkgroup_lists.len() < cp.talkgroup_lists.len());
    // Every remaining list is used by a kept channel.
    for list in &kept.scan_lists {
        assert!(
            kept.channels
                .iter()
                .any(|c| c.scan.scan_list.as_ref() == Some(&list.id))
        );
    }
    for list in &kept.talkgroup_lists {
        assert!(kept.channels.iter().any(
            |c| matches!(&c.mode, Mode::Dmr(d) if d.talkgroup_list.as_ref() == Some(&list.id))
        ));
    }
}

#[test]
fn keeping_everything_changes_nothing() {
    for set in 0..4 {
        let cp = import_fixture(set);
        let outcome = keep(&cp, json!({"kind": "channel", "match": {"all": []}}));
        assert_eq!(outcome.value.as_ref(), Some(&cp), "fixture {set}");
        assert!(
            outcome
                .diagnostics
                .iter()
                .all(|d| d.code == Code::SelectionKept)
        );
    }
}

#[test]
fn keep_on_every_fixture_leaves_every_reference_resolvable() {
    for set in 0..4 {
        let cp = import_fixture(set);
        for kind in [
            "channel",
            "zone",
            "scan_list",
            "talkgroup",
            "talkgroup_list",
            "radio_id",
        ] {
            // Keep the first half by position.
            let count = match kind {
                "channel" => cp.channels.len(),
                "zone" => cp.zones.len(),
                "scan_list" => cp.scan_lists.len(),
                "talkgroup" => cp.talkgroups.len(),
                "talkgroup_list" => cp.talkgroup_lists.len(),
                _ => cp.radio_ids.len(),
            };
            let selection =
                json!({"kind": kind, "match": {"position": {"from": 1, "to": count / 2 + 1}}});
            let kept = keep(&cp, selection).value.unwrap();
            assert_consistent(&kept);
        }
    }
}

#[test]
fn keep_with_a_bad_selection_returns_nothing_but_the_problems() {
    let cp = import_fixture(OPENGD77);
    let outcome = keep(&cp, channel_test("nope", "is", Some("1")));
    assert!(outcome.value.is_none());
    assert_eq!(outcome.diagnostics.len(), 1);
    assert_eq!(
        outcome.diagnostics.iter().next().unwrap().code,
        Code::UnknownSelectField
    );
}

#[test]
fn keeping_nothing_leaves_an_empty_kind() {
    let cp = import_fixture(OPENGD77);
    let kept = keep(&cp, json!({"kind": "channel", "match": {"any": []}}))
        .value
        .unwrap();
    assert!(kept.channels.is_empty());
    assert!(kept.zones.iter().all(|z| z.channels.is_empty()));
    assert_consistent(&kept);
}

#[test]
fn session_select_uses_the_working_copy() {
    let session = Session::new(import_fixture(OPENGD77), Bandplan::default_us());
    let selection = sel(channel_test("mode", "is", Some("dmr")));
    let outcome = session.select(&selection);
    assert_eq!(outcome.value.unwrap().len(), 5);
}
