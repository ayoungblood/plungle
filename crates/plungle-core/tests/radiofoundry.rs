//! Tests of the RadioFoundry / qdmr YAML driver (`radiofoundry`).
//!
//! `fixtures/qdmr/` holds real qdmr 0.11.2 exports (`dmrconf` output, older spelling: `analog` /
//! `digital`, `!<!default>`, `scanListRef`). `fixtures/radiofoundry/` holds two hand-written
//! examples from RadioFoundry's repository (`ham-*.yaml`, NOT CPS exports) and four files saved
//! by the Codeplug Editor itself (build 99a4c0ca, Save > qdmr YAML; see CONTINUITY.md).

// Integration tests are outside `cfg(test)`, so clippy.toml's allowances do not apply.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::collections::{HashMap, HashSet};

use plungle_core::diagnostics::{Code, Diagnostic, Diagnostics, Fatal, Severity};
use plungle_core::drivers::{self, Detection, Driver, GenerateOptions, ParseOptions};
use plungle_core::model::{
    CallType, Channel, ChannelScan, Codeplug, DmrSettings, Extras, FmSettings, Id, Mode, RadioId,
    ScanList, Talkgroup, TalkgroupList, TxPermit, Zone,
};
use plungle_core::package::FileSet;
use plungle_core::values::{
    ColorCode, CtcssTone, DcsCode, DmrNumber, Frequency, Power, Squelch, Timeout, Timeslot, Tone,
};
use saphyr::{LoadableYamlNode, Yaml};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures");
const QDMR_FILES: [&str; 3] = [
    "qdmr/basic.yaml",
    "qdmr/default.yaml",
    "qdmr/enumerate.yaml",
];
const RF_FILES: [&str; 2] = [
    "radiofoundry/ham-tier3.yaml",
    "radiofoundry/ham-p25-trunked.yaml",
];
const EDITOR_FILES: [&str; 4] = [
    "radiofoundry/default.yaml",
    "radiofoundry/basic.yaml",
    "radiofoundry/enumerate.yaml",
    "radiofoundry/modes.yaml",
];

// --- helpers ---------------------------------------------------------------------------------

fn driver() -> &'static dyn Driver {
    drivers::find("radiofoundry").expect("driver is registered")
}

fn fixture_text(path: &str) -> String {
    std::fs::read_to_string(format!("{FIXTURES}/{path}")).expect("fixture file")
}

fn files_with(name: &str, text: &str) -> FileSet {
    let mut files = FileSet::new();
    files.put(name, text.as_bytes().to_vec());
    files
}

fn fixture(path: &str) -> FileSet {
    let bytes = std::fs::read(format!("{FIXTURES}/{path}")).expect("fixture file");
    let mut files = FileSet::new();
    files.put(path.rsplit('/').next().unwrap(), bytes);
    files
}

fn parse(files: &FileSet) -> (Result<Codeplug, Fatal>, Diagnostics) {
    let mut diags = Diagnostics::new();
    let result = driver().parse(files, &ParseOptions::default(), &mut diags);
    (result, diags)
}

fn parse_ok(files: &FileSet) -> (Codeplug, Diagnostics) {
    let (result, diags) = parse(files);
    (result.expect("parse succeeds"), diags)
}

fn parse_text(text: &str) -> (Codeplug, Diagnostics) {
    parse_ok(&files_with("codeplug.yaml", text))
}

fn generate(codeplug: &Codeplug) -> (FileSet, Diagnostics) {
    let mut diags = Diagnostics::new();
    let files = driver()
        .generate(codeplug, &GenerateOptions::default(), &mut diags)
        .expect("generate succeeds");
    (files, diags)
}

fn yaml_of(files: &FileSet) -> String {
    assert_eq!(files.len(), 1, "one output file");
    String::from_utf8(
        files
            .get("codeplug.yaml")
            .expect("codeplug.yaml")
            .bytes
            .clone(),
    )
    .expect("UTF-8")
}

fn generate_text(codeplug: &Codeplug) -> (String, Diagnostics) {
    let (files, diags) = generate(codeplug);
    (yaml_of(&files), diags)
}

fn by_code(diags: &Diagnostics, code: Code) -> Vec<&Diagnostic> {
    diags.iter().filter(|d| d.code == code).collect()
}

fn channel<'a>(codeplug: &'a Codeplug, name: &str) -> &'a Channel {
    codeplug
        .channels
        .iter()
        .find(|c| c.name == name)
        .unwrap_or_else(|| panic!("no channel named {name}"))
}

fn fm(channel: &Channel) -> &FmSettings {
    match &channel.mode {
        Mode::Fm(fm) => fm,
        other => panic!("{} is not FM: {other:?}", channel.name),
    }
}

fn dmr(channel: &Channel) -> &DmrSettings {
    match &channel.mode {
        Mode::Dmr(dmr) => dmr,
        other => panic!("{} is not DMR: {other:?}", channel.name),
    }
}

fn mhz(text: &str) -> Frequency {
    Frequency::parse_mhz(text).unwrap()
}

fn ctcss(text: &str) -> Option<Tone> {
    Some(Tone::Ctcss(CtcssTone::parse_hz(text).unwrap()))
}

fn dcs(text: &str) -> Option<Tone> {
    Some(Tone::Dcs(DcsCode::parse(text).unwrap()))
}

fn extra<'a>(extras: &'a Extras, key: &str) -> Option<&'a str> {
    extras.get("radiofoundry")?.get(key).map(String::as_str)
}

fn talkgroup_name(codeplug: &Codeplug, id: &Option<Id>) -> Option<String> {
    let id = id.as_ref()?;
    Some(codeplug.talkgroup(id)?.name.clone())
}

fn fm_channel(id: &str, name: &str, rx: &str) -> Channel {
    Channel {
        id: Id::new(id),
        name: name.to_string(),
        rx_frequency: mhz(rx),
        tx_frequency: mhz(rx),
        rx_only: false,
        power: Power::Default,
        tx_timeout: Timeout::Default,
        tx_permit: TxPermit::Always,
        scan: ChannelScan::default(),
        mode: Mode::Fm(FmSettings {
            bandwidth: FmSettings::WIDE,
            squelch: Squelch::Default,
            rx_tone: None,
            tx_tone: None,
        }),
        provenance: None,
        extras: Extras::new(),
    }
}

fn dmr_channel(id: &str, name: &str, rx: &str) -> Channel {
    let mut c = fm_channel(id, name, rx);
    c.mode = Mode::Dmr(DmrSettings {
        timeslot: Timeslot::One,
        color_code: ColorCode::new(1).unwrap(),
        talkgroup: None,
        talkgroup_list: None,
        radio_id: None,
    });
    c
}

fn talkgroup(id: &str, name: &str, number: u32) -> Talkgroup {
    Talkgroup {
        id: Id::new(id),
        name: name.to_string(),
        number: DmrNumber::new(number).unwrap(),
        call_type: CallType::Group,
        alert: false,
        provenance: None,
        extras: Extras::new(),
    }
}

fn radio_id(id: &str, name: &str, number: u32) -> RadioId {
    RadioId {
        id: Id::new(id),
        name: name.to_string(),
        number: DmrNumber::new(number).unwrap(),
        provenance: None,
        extras: Extras::new(),
    }
}

fn zone(id: &str, name: &str, channels: &[&str]) -> Zone {
    Zone {
        id: Id::new(id),
        name: name.to_string(),
        channels: channels.iter().map(|c| Id::new(*c)).collect(),
        provenance: None,
        extras: Extras::new(),
    }
}

fn codeplug_with(channels: Vec<Channel>) -> Codeplug {
    Codeplug {
        channels,
        ..Codeplug::default()
    }
}

/// Generates one channel and returns the YAML block and the diagnostics.
fn one_channel(c: Channel) -> (String, Diagnostics) {
    generate_text(&codeplug_with(vec![c]))
}

// --- registration and detection --------------------------------------------------------------

#[test]
fn driver_is_registered_with_limits_from_the_spec() {
    let info = driver().info();
    assert_eq!(info.id, "radiofoundry");
    assert_eq!(info.name, "RadioFoundry Codeplug Editor (qdmr YAML)");
    assert!(info.can_parse && info.can_generate);
    assert_eq!(info.files, ["codeplug.yaml"]);
    assert_eq!(info.limits.channels, Some(1024));
    assert_eq!(info.limits.channel_name_len, Some(16));
    assert_eq!(info.limits.zones, Some(68));
    assert_eq!(info.limits.channels_per_zone, Some(80));
    assert_eq!(info.limits.talkgroups, Some(1024));
    assert_eq!(info.limits.talkgroup_lists, Some(76));
    assert_eq!(info.limits.talkgroups_per_list, Some(32));
    assert_eq!(info.limits.radio_id_name_len, Some(8));
    // Ranges differ per radio, so none are declared; the bandplan check covers frequencies.
    assert!(info.limits.frequency_ranges.is_empty());
    assert!(info.radios.iter().any(|r| r.contains("Retevis RT3S")));
    assert!(!info.export_instructions.is_empty() && !info.import_instructions.is_empty());
    assert!(drivers::all().iter().any(|d| d.info().id == "radiofoundry"));
}

#[test]
fn detects_qdmr_files_and_nothing_else() {
    // Only files with a `radioFoundry` block are certainly its own; plain qdmr files are
    // `qdmr`'s (this driver opens them too, hence Likely).
    for path in RF_FILES {
        assert_eq!(
            driver().detect(&fixture(path)),
            Detection::Certain,
            "{path}"
        );
    }
    for path in QDMR_FILES {
        assert_eq!(driver().detect(&fixture(path)), Detection::Likely, "{path}");
    }
    // Without a version line, channels plus radio IDs or contacts is still likely.
    let likely = files_with("x.yml", "radioIDs: []\nchannels: []\n");
    assert_eq!(driver().detect(&likely), Detection::Likely);
    for unrelated in [
        "name: just a mapping\n",
        "channels: []\n",
        "- a\n- b\n",
        "# comment: channels\n",
        "  channels:\n    version: 1\n",
    ] {
        assert_eq!(
            driver().detect(&files_with("x.yaml", unrelated)),
            Detection::No,
            "{unrelated:?}"
        );
    }
    // Other extensions and other formats are not this driver's.
    assert_eq!(
        driver().detect(&files_with("codeplug.txt", &fixture_text(QDMR_FILES[0]))),
        Detection::No
    );
    assert_eq!(driver().detect(&FileSet::new()), Detection::No);
    for other in drivers::all()
        .iter()
        .filter(|d| !["radiofoundry", "qdmr"].contains(&d.info().id))
    {
        assert_eq!(other.detect(&fixture(QDMR_FILES[0])), Detection::No);
    }
}

// --- parsing the qdmr 0.11.2 exports ---------------------------------------------------------

#[test]
fn parses_basic_counts_and_references() {
    let (cp, diags) = parse_ok(&fixture("qdmr/basic.yaml"));
    assert_eq!(cp.source.as_deref(), Some("radiofoundry"));
    assert_eq!(cp.channels.len(), 12);
    assert_eq!(cp.talkgroups.len(), 14);
    assert_eq!(cp.talkgroup_lists.len(), 2);
    assert_eq!(cp.scan_lists.len(), 2);
    assert_eq!(cp.zones.len(), 0);
    assert_eq!(cp.radio_ids.len(), 1);
    assert_eq!(cp.radio_ids[0].number.value(), 654_321);
    assert_eq!(cp.radio_ids[0].name, "R");
    assert!(!diags.has_errors(), "{:?}", diags);
    assert_eq!(diags.count(Severity::Warning), 0, "{diags:?}");

    // Group lists keep their members in order.
    let rmham = cp
        .talkgroup_lists
        .iter()
        .find(|l| l.name == "RMHAM")
        .unwrap();
    let names: Vec<_> = rmham
        .talkgroups
        .iter()
        .map(|t| cp.talkgroup(t).unwrap().name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "700 RMH Wide",
            "705 RMH East",
            "719 RMH South",
            "720 RMH Central",
            "721 RMH North"
        ]
    );
    let scan = cp
        .scan_lists
        .iter()
        .find(|l| l.name == "VHF Repeater")
        .unwrap();
    assert_eq!(scan.channels.len(), 6);
    // The information about what is kept but not converted.
    assert_eq!(by_code(&diags, Code::UnsupportedFeature).len(), 1);
    assert_eq!(
        by_code(&diags, Code::UnsupportedFeature)[0].severity,
        Severity::Info
    );
}

#[test]
fn parses_basic_talkgroups() {
    let (cp, _) = parse_ok(&fixture("qdmr/basic.yaml"));
    let tg = |name: &str| cp.talkgroups.iter().find(|t| t.name == name).unwrap();
    assert_eq!(tg("LOCAL 2").number.value(), 2);
    assert_eq!(tg("BM KC Wide").number.value(), 313_136);
    assert_eq!(tg("Private123456").call_type, CallType::Private);
    assert_eq!(tg("ALL CALL").call_type, CallType::AllCall);
    assert_eq!(tg("ALL CALL").number, DmrNumber::ALL_CALL);
    assert!(tg("BM Colorado Ring").alert);
    assert!(!tg("BM Global").alert);
}

#[test]
fn parses_basic_fm_channels_field_by_field() {
    let (cp, _) = parse_ok(&fixture("qdmr/basic.yaml"));

    // qdmr 0.11 writes floats like 146.52000000000001; they are exact frequencies.
    let simplex = channel(&cp, "2m Simplex");
    assert_eq!(simplex.rx_frequency, mhz("146.52"));
    assert_eq!(simplex.tx_frequency, mhz("146.52"));
    assert!(!simplex.rx_only);
    assert_eq!(simplex.power, Power::Default);
    assert_eq!(simplex.tx_timeout, Timeout::Default);
    assert_eq!(simplex.tx_permit, TxPermit::Always);
    assert_eq!(fm(simplex).bandwidth, FmSettings::WIDE);
    assert_eq!(fm(simplex).squelch, Squelch::Default);
    assert_eq!(extra(&simplex.extras, "id"), Some("ch1"));
    assert_eq!(channel(&cp, "70cm Simplex").rx_frequency, mhz("446"));

    let tone = channel(&cp, "VA Rep T>T");
    assert_eq!(tone.rx_frequency, mhz("145.115"));
    assert_eq!(tone.tx_frequency, mhz("144.515"));
    assert_eq!(fm(tone).rx_tone, ctcss("67"));
    assert_eq!(fm(tone).tx_tone, ctcss("250.3")); // qdmr wrote 250.300003
    assert!(tone.scan.scan_list.is_some());

    let codes = channel(&cp, "VA Rep D>D");
    assert_eq!(fm(codes).rx_tone, dcs("D023N"));
    assert_eq!(fm(codes).tx_tone, dcs("D754I")); // -754: inverted

    let max = channel(&cp, "VA PMax TOT60");
    assert_eq!(max.power, Power::Default); // levels have no wattage: kept as a name
    assert_eq!(extra(&max.extras, "power"), Some("Max"));
    assert_eq!(max.tx_timeout, Timeout::Seconds(60));
    assert_eq!(fm(max).rx_tone, ctcss("100"));
    assert_eq!(fm(max).tx_tone, dcs("D754N"));

    let mid = channel(&cp, "VA PMid TOToff");
    assert_eq!(extra(&mid.extras, "power"), Some("Mid"));
    assert_eq!(mid.tx_timeout, Timeout::Off);
    assert_eq!(fm(mid).tx_tone, dcs("D023I"));

    let free = channel(&cp, "VA TXAcfree Sq1");
    assert_eq!(free.tx_permit, TxPermit::ChannelFree);
    assert_eq!(fm(free).squelch, Squelch::Percent(10));
    let admit_tone = channel(&cp, "VA TXAtone SqOpen");
    assert_eq!(admit_tone.tx_permit, TxPermit::DifferentTone);
    assert_eq!(fm(admit_tone).squelch, Squelch::Default); // 0 is "default" for RadioFoundry

    let frs = channel(&cp, "FRS 03");
    assert_eq!(fm(frs).bandwidth, FmSettings::NARROW);
    assert_eq!(frs.rx_frequency, mhz("462.6125"));
    assert_eq!(extra(&frs.extras, "power"), Some("Low"));
}

#[test]
fn parses_basic_dmr_channels_field_by_field() {
    let (cp, _) = parse_ok(&fixture("qdmr/basic.yaml"));

    let first = channel(&cp, "UD S1CC1 TXAcfree");
    assert_eq!(first.rx_frequency, mhz("438.7"));
    assert_eq!(first.tx_frequency, mhz("433.7"));
    assert_eq!(first.tx_permit, TxPermit::ChannelFree);
    assert_eq!(dmr(first).color_code.value(), 1);
    assert_eq!(dmr(first).timeslot, Timeslot::One);
    assert_eq!(
        talkgroup_name(&cp, &dmr(first).talkgroup).as_deref(),
        Some("LOCAL 2")
    );
    assert_eq!(dmr(first).talkgroup_list, None);
    assert_eq!(dmr(first).radio_id, None); // `radioId: !default`

    let second = channel(&cp, "UD S2CC15 TXAcc");
    assert_eq!(second.tx_permit, TxPermit::SameColorCode);
    assert_eq!(dmr(second).color_code.value(), 15);
    assert_eq!(dmr(second).timeslot, Timeslot::Two);
    let list = dmr(second).talkgroup_list.as_ref().unwrap();
    assert_eq!(
        cp.talkgroup_lists
            .iter()
            .find(|l| &l.id == list)
            .unwrap()
            .name,
        "RMHAM"
    );
    assert_eq!(
        talkgroup_name(&cp, &dmr(second).talkgroup).as_deref(),
        Some("700 RMH Wide")
    );

    let rx_only = channel(&cp, "UD S1CC7 RXO");
    assert!(rx_only.rx_only);
    assert_eq!(dmr(rx_only).talkgroup, None);
    assert_eq!(dmr(rx_only).color_code.value(), 7);
}

#[test]
fn parses_default_as_an_empty_codeplug_without_errors() {
    let (cp, diags) = parse_ok(&fixture("qdmr/default.yaml"));
    assert_eq!(cp.channels.len() + cp.talkgroups.len() + cp.zones.len(), 0);
    assert!(!diags.has_errors());
    assert_eq!(extra(&cp.extras, "version"), Some("0.11.2"));
}

#[test]
fn parses_enumerate_and_reports_what_it_cannot_keep() {
    let (cp, diags) = parse_ok(&fixture("qdmr/enumerate.yaml"));
    assert_eq!(cp.channels.len(), 36);
    // Zones: one with only A, one with only B, one split into "Split AB A" and "Split AB B".
    let zones: Vec<_> = cp
        .zones
        .iter()
        .map(|z| (z.name.as_str(), z.channels.len()))
        .collect();
    assert_eq!(
        zones,
        [
            ("TXTOT ChA", 4),
            ("VOX ChB", 3),
            ("Split AB A", 7),
            ("Split AB B", 3)
        ]
    );
    assert_eq!(cp.scan_lists.len(), 2);
    assert_eq!(cp.talkgroup_lists.len(), 2);
    // "Private 33 Ring" has number 0 and cannot be a contact; the radio ID with number 0 too.
    assert_eq!(cp.talkgroups.len(), 7);
    assert!(cp.radio_ids.is_empty());
    let skipped = by_code(&diags, Code::RecordSkipped);
    assert_eq!(skipped.len(), 2, "{skipped:?}");
    assert!(
        skipped
            .iter()
            .any(|d| d.message.contains("Private 33 Ring") && d.severity == Severity::Error)
    );
    assert!(
        skipped
            .iter()
            .any(|d| d.message.contains("CALLSIGN") && d.severity == Severity::Warning)
    );
    // The one channel that used that radio ID loses the reference, with a warning.
    assert_eq!(by_code(&diags, Code::UnresolvedReference).len(), 1);

    assert_eq!(channel(&cp, "TXTOT Off").tx_timeout, Timeout::Off);
    assert_eq!(channel(&cp, "TXTOT 1s").tx_timeout, Timeout::Seconds(1));
    assert_eq!(channel(&cp, "TXTOT 999s").tx_timeout, Timeout::Seconds(999));
    assert_eq!(
        extra(&channel(&cp, "A Pwr Min").extras, "power"),
        Some("Min")
    );
    assert_eq!(extra(&channel(&cp, "VOX Off").extras, "vox"), Some("0"));
    assert!(channel(&cp, "Rx Only").rx_only);
    assert_eq!(
        fm(channel(&cp, "Squelch 10")).squelch,
        Squelch::Percent(100)
    );
    assert_eq!(
        fm(channel(&cp, "Bandwidth 12K5")).bandwidth,
        FmSettings::NARROW
    );
    assert_eq!(fm(channel(&cp, "CTCSS 250.3")).rx_tone, ctcss("250.3"));
    assert_eq!(dmr(channel(&cp, "D CC0")).color_code.value(), 0);
    assert_eq!(dmr(channel(&cp, "D TS 2")).timeslot, Timeslot::Two);
    assert_eq!(
        channel(&cp, "D Tx Admit CC").tx_permit,
        TxPermit::SameColorCode
    );
    // Roaming, APRS, scan list primary channels and settings are kept as text.
    assert!(extra(&channel(&cp, "Roaming Zone Default").extras, "roaming").is_some());
    assert!(
        extra(&cp.extras, "positioning")
            .unwrap()
            .contains("APRS APAT81")
    );
    let scan = cp.scan_lists.iter().find(|s| s.name == "PriCh").unwrap();
    assert_eq!(extra(&scan.extras, "primary"), Some("ch14"));
    // A contact with a very long name keeps it when reading.
    assert!(
        cp.talkgroups
            .iter()
            .any(|t| t.name == "VERYLONGGROUPNAMESOLONGHOLYCOW")
    );
}

// --- parsing the RadioFoundry examples -------------------------------------------------------

#[test]
fn parses_the_tier_iii_example() {
    let (cp, diags) = parse_ok(&fixture("radiofoundry/ham-tier3.yaml"));
    assert!(!diags.has_errors());
    assert_eq!(cp.channels.len(), 1);
    let c = &cp.channels[0];
    assert_eq!(c.name, "Ham Trunk");
    // The stand-in channel for a trunked system must stay receive only.
    assert!(c.rx_only);
    assert_eq!(c.rx_frequency, mhz("442.0125"));
    assert_eq!(c.tx_frequency, mhz("447.0125"));
    assert_eq!(
        talkgroup_name(&cp, &dmr(c).talkgroup).as_deref(),
        Some("USA")
    );
    assert!(dmr(c).talkgroup_list.is_some());
    assert_eq!(cp.talkgroups.len(), 5);
    assert_eq!(cp.talkgroups[4].call_type, CallType::Private);
    assert_eq!(cp.radio_ids[0].name, "N0CALL");
    assert_eq!(cp.radio_ids[0].number.value(), 9_990_001);
    assert_eq!(cp.zones.len(), 1);
    // The editor-owned blocks are kept as text, in the codeplug and on the channel.
    let top = extra(&cp.extras, "radioFoundry").unwrap();
    assert!(top.contains("type: T3") && top.contains("442.0125 MHz"));
    assert_eq!(
        extra(&c.extras, "radioFoundry"),
        Some("{mode: T3, system: sys1, transmit: true}")
    );
}

#[test]
fn parses_the_p25_trunked_example() {
    let (cp, diags) = parse_ok(&fixture("radiofoundry/ham-p25-trunked.yaml"));
    assert!(!diags.has_errors());
    assert_eq!(cp.channels.len(), 1);
    assert!(cp.channels[0].rx_only);
    assert_eq!(cp.talkgroups.len(), 4);
    let block = extra(&cp.channels[0].extras, "radioFoundry").unwrap();
    assert!(block.contains("settings: {followAll: false}"), "{block}");
    // Hex numbers and `~` survive as written.
    let top = extra(&cp.extras, "radioFoundry").unwrap();
    assert!(
        top.contains("wacn: 0x32350") && top.contains("sysid: ~"),
        "{top}"
    );
}

// --- the Codeplug Editor's own exports -------------------------------------------------------

#[test]
fn reads_the_editor_exports_without_problems() {
    for path in EDITOR_FILES {
        let (_, diags) = parse_ok(&fixture(path));
        let problems: Vec<_> = diags
            .iter()
            .filter(|d| d.severity >= Severity::Warning)
            .collect();
        if path.ends_with("default.yaml") {
            // A new codeplug has a radio ID numbered 0 ("no DMR ID yet").
            assert_eq!(problems.len(), 1, "{problems:?}");
            assert_eq!(problems[0].code, Code::RecordSkipped);
        } else if path.ends_with("modes.yaml") {
            // Every channel of a kind plungle cannot convert yet (all but the last two).
            assert_eq!(problems.len(), 10, "{problems:?}");
            assert!(problems.iter().all(|d| d.code == Code::UnsupportedFeature));
        } else {
            assert!(problems.is_empty(), "{path}: {problems:?}");
        }
    }
}

#[test]
fn channels_of_a_radiofoundry_kind_are_read_as_plain_channels_with_a_warning() {
    let (cp, diags) = parse_ok(&fixture("radiofoundry/modes.yaml"));
    let warned = |name: &str| {
        by_code(&diags, Code::UnsupportedFeature)
            .into_iter()
            .find(|d| d.location.item.as_ref().is_some_and(|i| i.name == name))
            .map(|d| d.message.clone())
    };
    for (name, mode) in [
        ("T3 Talk", "DMR Tier III trunked"),
        ("P25 Trunk", "P25 trunked"),
        ("P25 Simplex", "P25"),
        ("NXDN 4800", "NXDN"),
        ("AES Secure", "DMR AES (encrypted)"),
        ("YSF VW", "YSF (System Fusion)"),
    ] {
        let message = warned(name).unwrap_or_else(|| panic!("no warning for {name}"));
        assert!(message.contains(&format!("uses {mode},")), "{message}");
    }
    // A plain channel with only Accept Invalid CRC in its block is not one of them.
    assert_eq!(warned("DMR Bad CRC"), None);
    // RadioFoundry does not transmit on "P25 Rptr"; other formats would, so the warning says so.
    let rptr = warned("P25 Rptr").unwrap();
    assert!(rptr.contains("transmit: false"), "{rptr}");
    assert!(!channel(&cp, "P25 Rptr").rx_only);
    assert!(!warned("P25 Simplex").unwrap().contains("transmit: false"));
}

#[test]
fn reads_every_field_of_the_editors_enumerate_export() {
    let (cp, _) = parse_ok(&fixture("radiofoundry/enumerate.yaml"));
    assert_eq!(cp.channels.len(), 44);
    assert_eq!(cp.talkgroups.len(), 5);
    assert_eq!(cp.talkgroup_lists.len(), 2);
    assert_eq!(cp.radio_ids.len(), 2);
    let zones: Vec<_> = cp
        .zones
        .iter()
        .map(|z| (z.name.as_str(), z.channels.len()))
        .collect();
    // The editor splits a zone with an A and a B list into two zones on import.
    assert_eq!(
        zones,
        [
            ("Analog", 28),
            ("Digital", 16),
            ("Split A", 2),
            ("Split B", 2),
            ("Empty Zone", 0)
        ]
    );

    // Power level names have no wattage: the model says "default" and the name is kept.
    for level in ["Min", "Low", "Mid", "High", "Max"] {
        let c = channel(&cp, &format!("Power {level}"));
        assert_eq!(c.power, Power::Default);
        assert_eq!(extra(&c.extras, "power"), Some(level));
    }
    assert_eq!(extra(&channel(&cp, "Power Default").extras, "power"), None);
    assert_eq!(fm(channel(&cp, "Power Min")).bandwidth, FmSettings::NARROW);
    assert_eq!(fm(channel(&cp, "Power High")).bandwidth, FmSettings::WIDE);

    let tones = |name: &str| {
        let f = fm(channel(&cp, name));
        (f.rx_tone, f.tx_tone)
    };
    assert_eq!(tones("CTCSS Both"), (ctcss("67.0"), ctcss("254.1")));
    assert_eq!(tones("CTCSS TX Only"), (None, ctcss("100.0")));
    assert_eq!(tones("DCS Normal"), (dcs("D023N"), dcs("D754N")));
    assert_eq!(tones("DCS Inverted"), (dcs("D023I"), dcs("D754I")));
    assert_eq!(tones("DCS RX CTCSS TX"), (dcs("D411N"), ctcss("88.5")));
    for (name, percent) in [("Squelch 1", 10), ("Squelch 5", 50), ("Squelch 10", 100)] {
        assert_eq!(fm(channel(&cp, name)).squelch, Squelch::Percent(percent));
    }
    for (name, seconds) in [("TOT 15 s", 15), ("TOT 3 min", 180), ("TOT Max", 3825)] {
        assert_eq!(channel(&cp, name).tx_timeout, Timeout::Seconds(seconds));
    }
    assert_eq!(channel(&cp, "Power Min").tx_timeout, Timeout::Default);
    assert!(channel(&cp, "RX Only Air").rx_only && channel(&cp, "DMR RX Only").rx_only);
    assert!(channel(&cp, "Skip Zone").scan.skip_zone);
    assert!(channel(&cp, "Skip All").scan.skip_all);
    assert_eq!(channel(&cp, "Odd Step 2.5k").rx_frequency, mhz("446.0025"));

    // DMR fields and references.
    let d = dmr(channel(&cp, "CC0 TS1"));
    assert_eq!((d.color_code.value(), d.timeslot), (0, Timeslot::One));
    let d = dmr(channel(&cp, "CC15 TS2"));
    assert_eq!((d.color_code.value(), d.timeslot), (15, Timeslot::Two));
    let list = dmr(channel(&cp, "Group List"))
        .talkgroup_list
        .clone()
        .unwrap();
    let list = cp.talkgroup_lists.iter().find(|l| l.id == list).unwrap();
    assert_eq!(list.name, "Three Groups");
    let tg = |name: &str| {
        let id = dmr(channel(&cp, name)).talkgroup.clone().unwrap();
        cp.talkgroup(&id).unwrap().clone()
    };
    assert_eq!(tg("Private Call").call_type, CallType::Private);
    assert_eq!(
        (tg("All Call").call_type, tg("All Call").number.value()),
        (CallType::AllCall, 16_777_215)
    );
    assert_eq!(dmr(channel(&cp, "No Contact")).talkgroup, None);
    let id = dmr(channel(&cp, "Club Radio ID")).radio_id.clone().unwrap();
    let club = cp.radio_ids.iter().find(|r| r.id == id).unwrap();
    assert_eq!(club.number.value(), 9_990_654);

    // What plungle doesn't model is kept as the editor wrote it.
    let kept = |name: &str, key: &str| extra(&channel(&cp, name).extras, key).map(str::to_string);
    assert_eq!(kept("VOX On", "vox").as_deref(), Some("1"));
    assert_eq!(
        kept("No Beep No Eco", "openGD77.beep").as_deref(),
        Some("false")
    );
    assert_eq!(
        kept("Location", "openGD77.location").as_deref(),
        Some("DM79ma")
    );
    assert_eq!(kept("APRS 144.39", "aprs").as_deref(), Some("aprs1"));
    assert!(kept("Roaming", "roaming").is_some());
    assert_eq!(
        kept("Talkaround", "extended").as_deref(),
        Some("{talkaround: true}")
    );
    assert_eq!(
        kept("Alias Both", "openGD77.talkerAliasTS1").as_deref(),
        Some("Both")
    );
    let group_ts1 = cp
        .talkgroups
        .iter()
        .find(|t| t.name == "Group TS1")
        .unwrap();
    assert_eq!(
        extra(&group_ts1.extras, "openGD77.timeSlotOverride"),
        Some("TS1")
    );
    assert!(
        extra(&cp.extras, "contacts.dtmf")
            .unwrap()
            .contains("123*#A")
    );
    assert!(
        extra(&cp.extras, "positioning")
            .unwrap()
            .contains("icon: Jogger")
    );
    assert!(
        extra(&cp.extras, "settings.gnss")
            .unwrap()
            .contains("DM79ma")
    );
}

/// A YAML document as comparable data: map keys in any order, `key: ~` and `key: []` the same as
/// no key, tags kept. The editor writes `rxTone: ~` and `positioning: []` where plungle leaves
/// the key out; both mean "none".
fn data(y: &Yaml) -> serde_json::Value {
    use serde_json::Value;
    match y {
        Yaml::Mapping(m) => Value::Object(
            m.iter()
                .filter(|(_, v)| !v.is_null() && v.as_sequence().is_none_or(|s| !s.is_empty()))
                .map(|(k, v)| (scalar(k), data(v)))
                .collect(),
        ),
        Yaml::Sequence(s) => Value::Array(s.iter().map(data).collect()),
        Yaml::Tagged(tag, inner) => Value::String(format!("{tag:?} {}", scalar(inner))),
        other => Value::String(scalar(other)),
    }
}

#[test]
fn rewriting_an_editor_export_gives_back_the_same_data() {
    // Checked in the editor too (2026-12-22): it opens plungle's files without notes and saves
    // them byte for byte as the fixtures. default.yaml is left out here: its radio ID numbered 0
    // is dropped, which the editor reads as the same "no DMR ID".
    for path in &EDITOR_FILES[1..] {
        let original = fixture_text(path);
        let (cp, _) = parse_text(&original);
        let (written, diags) = generate_text(&cp);
        assert!(!diags.has_errors(), "{path}: {diags:?}");
        let before = data(&Yaml::load_from_str(&original).unwrap()[0]);
        let after = data(&Yaml::load_from_str(&written).unwrap()[0]);
        assert_eq!(before, after, "{path}\n{written}");
    }
}

// --- values and spellings --------------------------------------------------------------------

const OLD_SPELLING: &str = "---
version: 0.11.2
settings:
  defaultID: id1
radioIDs:
  - dmr: {id: id1, name: Me, number: 1234567}
  - dmr: {id: id2, name: Other, number: 7654321}
contacts:
  - dmr: {id: cont1, name: TG 9, ring: false, type: GroupCall, number: 9}
groupLists:
  - {id: grp1, name: List, contacts: [cont1]}
channels:
  - analog:
      id: ch1
      name: Simplex
      rxFrequency: 146.52000000000001
      txFrequency: 146.52000000000001
      rxOnly: false
      scanListRef: scan1
      admit: Always
      bandwidth: Wide
      power: !<!default> \"\"
      timeout: !<!default> \"\"
      vox: !<!default> \"\"
      squelch: !<!default> \"\"
  - digital:
      id: ch2
      name: Repeater
      rxFrequency: 439.5625 MHz
      txFrequency: 434.5625 MHz
      rxOnly: false
      admit: Always
      colorCode: 1
      timeSlot: TS2
      radioId: id2
      groupList: grp1
      contact: cont1
      power: !<!default> \"\"
      timeout: 3 min
      vox: !<!default> \"\"
zones:
  - {id: zone1, name: Local, A: [ch1, ch2], B: []}
scanLists:
  - id: scan1
    name: Scan
    channels: [ch1, ch2]
...
";

const NEW_SPELLING: &str = "---
version: 0.15.1
settings: {defaultID: id1}
radioIDs:
  - dmr: {id: id1, name: Me, number: 1234567}
  - dmr: {id: id2, name: Other, number: 7654321}
contacts:
  - dmr: {id: cont1, name: TG 9, ring: false, type: GroupCall, number: 9}
groupLists:
  - {id: grp1, name: List, contacts: [cont1]}
channels:
  - fm:
      id: ch1
      name: Simplex
      rxFrequency: 146.52 MHz
      txFrequency: 146520 kHz
      rxOnly: false
      scanList: scan1
      admit: Always
      bandwidth: Wide
      power: !default \"\"
      timeout: !default \"\"
      vox: !default \"\"
      squelch: !default \"\"
  - dmr:
      id: ch2
      name: Repeater
      rxFrequency: 439.5625 MHz
      txFrequency: 434562500 Hz
      rxOnly: false
      admit: Always
      colorCode: 1
      timeSlot: TS2
      radioId: id2
      groupList: grp1
      contact: cont1
      power: !default \"\"
      timeout: 180
      vox: !default \"\"
zones:
  - {id: zone1, name: Local, A: [ch1, ch2], B: []}
scanLists:
  - {id: scan1, name: Scan, channels: [ch1, ch2]}
...
";

/// The codeplug as comparable JSON: no provenance, no `version` extra, and references by name.
fn canon(cp: &Codeplug) -> serde_json::Value {
    let mut names: HashMap<String, String> = HashMap::new();
    for c in &cp.channels {
        names.insert(c.id.to_string(), format!("channel:{}", c.name));
    }
    for t in &cp.talkgroups {
        names.insert(t.id.to_string(), format!("talkgroup:{}", t.name));
    }
    for l in &cp.talkgroup_lists {
        names.insert(l.id.to_string(), format!("list:{}", l.name));
    }
    for s in &cp.scan_lists {
        names.insert(s.id.to_string(), format!("scan:{}", s.name));
    }
    for r in &cp.radio_ids {
        names.insert(r.id.to_string(), format!("radio:{}", r.name));
    }
    let mut value = serde_json::to_value(cp).unwrap();
    fn walk(v: &mut serde_json::Value, names: &HashMap<String, String>, depth: usize) {
        match v {
            serde_json::Value::Object(map) => {
                map.remove("provenance");
                if depth == 2 {
                    map.remove("id");
                }
                for (key, child) in map.iter_mut() {
                    if key == "extras" {
                        continue;
                    }
                    walk(child, names, depth + 1);
                }
            }
            serde_json::Value::Array(items) => {
                items.iter_mut().for_each(|i| walk(i, names, depth + 1))
            }
            serde_json::Value::String(s) => {
                if let Some(name) = names.get(s.as_str()) {
                    *s = name.clone();
                }
            }
            _ => {}
        }
    }
    walk(&mut value, &names, 0);
    if let Some(extras) = value["extras"]["radiofoundry"].as_object_mut() {
        extras.remove("version");
    }
    value
}

#[test]
fn both_element_spellings_and_default_tags_read_the_same() {
    let (old, old_diags) = parse_text(OLD_SPELLING);
    let (new, _) = parse_text(NEW_SPELLING);
    assert_eq!(canon(&old), canon(&new));
    assert!(!old_diags.has_errors());
    // Spot checks of what both contain.
    assert_eq!(old.channels.len(), 2);
    assert_eq!(old.channels[0].tx_frequency, mhz("146.52"));
    assert_eq!(old.channels[1].tx_timeout, Timeout::Seconds(180));
    assert_eq!(
        old.channels[0].scan.scan_list.as_ref().unwrap().as_str(),
        "scan"
    );
    // The default radio ID is the radio's own (first); a channel using the other one names it.
    assert_eq!(old.radio_ids[0].name, "Me");
    let other = dmr(&old.channels[1]).radio_id.as_ref().unwrap();
    assert_eq!(
        old.radio_ids.iter().find(|r| &r.id == other).unwrap().name,
        "Other"
    );
}

#[test]
fn the_default_radio_id_comes_first_and_is_not_repeated_on_channels() {
    let text = NEW_SPELLING
        .replace("settings: {defaultID: id1}", "settings: {defaultID: id2}")
        .replace("radioId: id2", "radioId: id1");
    let (cp, _) = parse_text(&text);
    assert_eq!(cp.radio_ids[0].name, "Other");
    // The channel uses id1 ("Me"), which is no longer the default, so it is named.
    let used = dmr(&cp.channels[1]).radio_id.as_ref().unwrap();
    assert_eq!(
        cp.radio_ids.iter().find(|r| &r.id == used).unwrap().name,
        "Me"
    );
    let text = NEW_SPELLING.replace("radioId: id2", "radioId: id1");
    let (cp, _) = parse_text(&text);
    assert_eq!(dmr(&cp.channels[1]).radio_id, None);
}

#[test]
fn units_durations_and_unreadable_values_in_channels() {
    let text = "---
channels:
  - fm:
      id: a
      name: Units
      rxFrequency: 0.1465 GHz
      txFrequency: 146500 kHz
      timeout: 90 s
      squelch: 5
      bandwidth: Narrow
      rxTone: {ctcss: 88.5 Hz}
      txTone: {dcs: +023}
  - fm:
      id: b
      name: Bad
      rxFrequency: 146.52
      txFrequency: nonsense
      timeout: soon
      power: Huge
      admit: Sometimes
      squelch: 11
      bandwidth: Medium
      rxTone: {ctcss: 5}
      txTone: [1, 2]
      rxOnly: maybe
  - fm:
      id: c
      name: Infinite
      rxFrequency: 146.52
      timeout: infinite
  - fm:
      id: d
      name: Half minute
      rxFrequency: 146.52
      timeout: 0.5 min
  - fm: {id: e, name: No frequency}
  - fm: {id: f, name: Bad frequency, rxFrequency: 146.52 parsecs}
  - weird: {id: g, name: Odd}
  - just a string
";
    let (cp, diags) = parse_text(text);
    assert_eq!(cp.channels.len(), 4);
    let units = channel(&cp, "Units");
    assert_eq!(units.rx_frequency, mhz("146.5"));
    assert_eq!(units.tx_frequency, mhz("146.5"));
    assert_eq!(units.tx_timeout, Timeout::Seconds(90));
    assert_eq!(fm(units).squelch, Squelch::Percent(50));
    assert_eq!(fm(units).rx_tone, ctcss("88.5"));
    assert_eq!(fm(units).tx_tone, dcs("D023N"));
    assert_eq!(channel(&cp, "Infinite").tx_timeout, Timeout::Off);
    assert_eq!(channel(&cp, "Half minute").tx_timeout, Timeout::Seconds(30));

    // Bad optional values get safe replacements; a bad TX frequency makes the channel receive
    // only instead of transmitting somewhere unintended.
    let bad = channel(&cp, "Bad");
    assert!(bad.rx_only);
    assert_eq!(bad.tx_frequency, bad.rx_frequency);
    assert_eq!(bad.tx_timeout, Timeout::Default);
    assert_eq!(bad.power, Power::Default);
    assert_eq!(extra(&bad.extras, "power"), None);
    assert_eq!(bad.tx_permit, TxPermit::ChannelFree);
    assert_eq!(fm(bad).squelch, Squelch::Default);
    assert_eq!(fm(bad).bandwidth, FmSettings::NARROW);
    assert_eq!(fm(bad).rx_tone, None);
    assert_eq!(fm(bad).tx_tone, None);
    let invalid = by_code(&diags, Code::InvalidValue);
    for field in [
        "txFrequency",
        "timeout",
        "power",
        "admit",
        "squelch",
        "bandwidth",
        "rxTone",
        "txTone",
        "rxOnly",
    ] {
        assert!(
            invalid
                .iter()
                .any(|d| d.location.column.as_deref() == Some(field)),
            "{field}: {invalid:?}"
        );
    }
    // Unusable elements are skipped or reported by kind.
    assert_eq!(by_code(&diags, Code::RecordSkipped).len(), 3, "{diags:?}");
    assert_eq!(by_code(&diags, Code::UnsupportedFeature).len(), 1);
    assert!(invalid.iter().all(|d| d.location.line.is_some()));
}

#[test]
fn dangling_and_duplicate_references_are_reported_and_dropped() {
    let text = "---
radioIDs:
  - dmr: {id: id1, name: Me, number: 1}
contacts:
  - dmr: {id: c1, name: One, type: GroupCall, number: 1}
  - dmr: {id: c1, name: Again, type: GroupCall, number: 2}
groupLists:
  - {id: g1, name: List, contacts: [c1, nope]}
channels:
  - dmr:
      id: ch1
      name: Chan
      rxFrequency: 440
      contact: gone
      groupList: nolist
      radioId: noid
      scanList: noscan
zones:
  - {id: z1, name: Zone, A: [ch1, ch9], B: []}
scanLists:
  - {id: s1, name: Scan, channels: [ch1, ch8]}
";
    let (cp, diags) = parse_text(text);
    assert_eq!(
        by_code(&diags, Code::UnresolvedReference).len(),
        7,
        "{diags:#?}"
    );
    assert_eq!(by_code(&diags, Code::AmbiguousName).len(), 1);
    assert_eq!(cp.talkgroup_lists[0].talkgroups.len(), 1);
    assert_eq!(cp.zones[0].channels.len(), 1);
    assert_eq!(cp.scan_lists[0].channels.len(), 1);
    let c = &cp.channels[0];
    assert_eq!(
        (
            dmr(c).talkgroup.clone(),
            dmr(c).talkgroup_list.clone(),
            dmr(c).radio_id.clone()
        ),
        (None, None, None)
    );
    assert_eq!(c.scan.scan_list, None);
    // Cross-references stay consistent for the shared model.
    assert!(cp.channel(&cp.zones[0].channels[0]).is_some());
}

#[test]
fn scalar_names_that_look_like_other_types_stay_text() {
    let text = "---
channels:
  - fm: {id: a, name: 0201, rxFrequency: 146.52}
  - fm: {id: b, name: true, rxFrequency: 146.52}
  - fm: {id: c, name: \"1.50\", rxFrequency: 146.52}
  - fm: {id: d, name: ~, rxFrequency: 146.52}
";
    let (cp, _) = parse_text(text);
    let names: Vec<_> = cp.channels.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["0201", "true", "1.50", ""]);
}

#[test]
fn several_yaml_files_read_the_one_that_looks_like_qdmr() {
    let mut files = fixture("qdmr/basic.yaml");
    files.put("a.yaml", b"unrelated: true\n".to_vec());
    files.put("notes.txt", b"hello".to_vec());
    let (cp, diags) = parse_ok(&files);
    assert_eq!(cp.channels.len(), 12);
    assert_eq!(by_code(&diags, Code::UnusedFile).len(), 2);
}

// --- round trips -----------------------------------------------------------------------------

/// What `generate` changes in a codeplug read from a file (documented in
/// docs/radios/radiofoundry.md): names are cut to the program's lengths, "no timeout" becomes
/// the default, and timeouts are in steps of 15 s.
fn as_written(cp: &Codeplug) -> Codeplug {
    let mut cp = cp.clone();
    let cut = |name: &mut String, max: usize| *name = name.chars().take(max).collect();
    for c in &mut cp.channels {
        cut(&mut c.name, 16);
        c.tx_timeout = match c.tx_timeout {
            Timeout::Off | Timeout::Seconds(0) => Timeout::Default,
            Timeout::Seconds(s) => Timeout::Seconds((s / 15 * 15).clamp(15, 255 * 15)),
            other => other,
        };
    }
    cp.talkgroups.iter_mut().for_each(|t| cut(&mut t.name, 16));
    cp.talkgroup_lists
        .iter_mut()
        .for_each(|l| cut(&mut l.name, 16));
    cp.zones.iter_mut().for_each(|z| cut(&mut z.name, 16));
    cp.radio_ids.iter_mut().for_each(|r| cut(&mut r.name, 8));
    cp
}

#[test]
fn parse_generate_parse_gives_the_same_codeplug() {
    for path in QDMR_FILES.into_iter().chain(RF_FILES).chain(EDITOR_FILES) {
        let (first, _) = parse_ok(&fixture(path));
        let (text, _) = generate_text(&first);
        let (second, diags) = parse_text(&text);
        assert_eq!(
            canon(&as_written(&first)),
            canon(&second),
            "{path}\n{text}\n{diags:?}"
        );
        // The same codeplug, to the same bytes, no matter how often it is converted.
        let (again, _) = generate_text(&second);
        assert_eq!(text, again, "{path}");
    }
}

#[test]
fn the_radiofoundry_blocks_survive_a_round_trip() {
    for path in RF_FILES.into_iter().chain(["radiofoundry/modes.yaml"]) {
        let original = fixture_text(path);
        let (cp, _) = parse_text(&original);
        let (written, diags) = generate_text(&cp);
        assert_eq!(diags.count(Severity::Warning), 0, "{path}: {diags:?}");
        let before = &Yaml::load_from_str(&original).unwrap()[0];
        let after = &Yaml::load_from_str(&written).unwrap()[0];
        assert!(before.as_mapping_get("radioFoundry").is_some());
        assert_eq!(
            before.as_mapping_get("radioFoundry"),
            after.as_mapping_get("radioFoundry"),
            "{path}\n{written}"
        );
        fn channel_block<'a, 'b>(doc: &'b Yaml<'a>) -> &'b Yaml<'a> {
            let element = &doc
                .as_mapping_get("channels")
                .unwrap()
                .as_sequence()
                .unwrap()[0];
            let inner = element.as_mapping().unwrap().values().next().unwrap();
            inner.as_mapping_get("radioFoundry").unwrap()
        }
        assert_eq!(channel_block(before), channel_block(after), "{path}");
        // The channel id the blocks refer to (`fallback`, `system`) is kept, and the RX-only
        // stand-in channel stays RX only.
        assert!(written.contains("id: ch1"), "{written}");
        assert!(written.contains("rxOnly: true"), "{written}");
    }
}

#[test]
fn json_round_trip_generates_the_same_yaml() {
    for path in QDMR_FILES.into_iter().chain(EDITOR_FILES) {
        let (cp, _) = parse_ok(&fixture(path));
        let json = serde_json::to_string(&cp).unwrap();
        let back: Codeplug = serde_json::from_str(&json).unwrap();
        assert_eq!(generate_text(&cp).0, generate_text(&back).0, "{path}");
    }
}

#[test]
fn what_generate_changes_in_the_qdmr_exports_is_reported() {
    let (cp, _) = parse_ok(&fixture("qdmr/basic.yaml"));
    let (_, diags) = generate(&cp);
    // 17-character names, a timeout of "off", and four channels with a TX admit setting that
    // the editor drops.
    assert_eq!(by_code(&diags, Code::NameTruncated).len(), 2);
    let changed = by_code(&diags, Code::ValueChanged);
    assert_eq!(changed.len(), 2, "{changed:?}");
    assert!(
        changed
            .iter()
            .any(|d| d.message.contains("ignores the TX admit"))
    );
    assert!(
        changed
            .iter()
            .any(|d| d.location.field.as_deref() == Some("tx_timeout"))
    );
    assert_eq!(by_code(&diags, Code::DataNotWritten).len(), 1);
}

// --- generated syntax ------------------------------------------------------------------------

#[test]
fn writes_qdmr_015_layout() {
    let (cp, _) = parse_ok(&fixture("radiofoundry/ham-tier3.yaml"));
    let (text, _) = generate_text(&cp);
    assert!(text.starts_with("---\nversion: 0.15.1\nsettings: {defaultID: id1}\n"));
    assert!(text.ends_with("\n...\n"));
    assert!(!text.contains('\r'));
    assert!(text.contains("radioIDs:\n  - dmr: {id: id1, name: N0CALL, number: 9990001}\n"));
    assert!(text.contains("  - dmr: {id: cont1, name: Worldwide, ring: false, type: GroupCall, number: 91, openGD77: {timeSlotOverride: None}}\n"));
    assert!(text.contains(
        "groupLists:\n  - {id: grp1, name: Ham Trunk, contacts: [cont1, cont2, cont3, cont4]}\n"
    ));
    assert!(text.contains("  - dmr:\n      id: ch1\n      name: Ham Trunk\n      rxFrequency: 442.0125 MHz\n      txFrequency: 447.0125 MHz\n      rxOnly: true\n      admit: Always\n      colorCode: 1\n      timeSlot: TS1\n      radioId: !default \"\"\n      groupList: grp1\n      contact: cont3\n"));
    assert!(text.contains("zones:\n  - {id: zone1, name: Ham Trunk, A: [ch1], B: []}\n"));
    assert!(text.contains("radioFoundry:\n  systems:\n    - id: sys1\n      type: T3\n"));
    assert!(text.contains("      settings: {model: 3, net: 1, category: a, colorCode: 1, registerTalkgroups: true, privateCalls: true, learnSystem: false, sites: []}\n"));
}

#[test]
fn top_level_keys_are_in_qdmr_order_and_every_reference_resolves() {
    for path in QDMR_FILES.into_iter().chain(RF_FILES).chain(EDITOR_FILES) {
        let (cp, _) = parse_ok(&fixture(path));
        assert_independent_read(&generate_text(&cp).0);
    }
    // A codeplug built from scratch, using every kind of reference.
    let (text, _) = generate_text(&sample_codeplug());
    assert_independent_read(&text);
}

fn scalar(y: &Yaml) -> String {
    let y = match y {
        Yaml::Tagged(_, inner) => inner,
        other => other,
    };
    y.as_str()
        .map(str::to_string)
        .or_else(|| y.as_integer().map(|i| i.to_string()))
        .unwrap_or_else(|| format!("{y:?}"))
}

/// Reads `text` with saphyr's own loader (independent of plungle's reader) and checks the
/// top-level key order and that every reference names an element that exists.
fn assert_independent_read(text: &str) {
    let docs = Yaml::load_from_str(text).unwrap_or_else(|e| panic!("{e}\n{text}"));
    assert_eq!(docs.len(), 1);
    let root = docs[0].as_mapping().expect("a mapping");
    let keys: Vec<String> = root.keys().map(scalar).collect();
    let order = [
        "version",
        "settings",
        "radioIDs",
        "contacts",
        "groupLists",
        "channels",
        "zones",
        "scanLists",
        "positioning",
        "roaming",
        "commercial",
        "sms",
        "radioFoundry",
    ];
    let positions: Vec<usize> = keys
        .iter()
        .map(|k| {
            order
                .iter()
                .position(|o| o == k)
                .unwrap_or_else(|| panic!("unexpected key {k}"))
        })
        .collect();
    assert!(positions.windows(2).all(|w| w[0] < w[1]), "{keys:?}");
    assert_eq!(&keys[..2], ["version", "settings"]);

    // Each element's body: `- dmr: {...}` has one key; group lists, zones and scan lists don't.
    fn get_key<'a, 'b>(root: &'b saphyr::Mapping<'a>, key: &str) -> Option<&'b Yaml<'a>> {
        root.iter()
            .find(|(k, _)| k.as_str() == Some(key))
            .map(|(_, v)| v)
    }
    fn bodies_of<'a, 'b>(
        root: &'b saphyr::Mapping<'a>,
        section: &str,
        wrapped: bool,
    ) -> Vec<&'b Yaml<'a>> {
        let Some(list) = get_key(root, section) else {
            return Vec::new();
        };
        list.as_sequence()
            .unwrap()
            .iter()
            .map(|item| {
                if wrapped {
                    item.as_mapping().unwrap().values().next().unwrap()
                } else {
                    item
                }
            })
            .collect()
    }
    let bodies = |section: &str, wrapped: bool| bodies_of(root, section, wrapped);
    let ids = |bodies: &[&Yaml]| -> HashSet<String> {
        let ids: Vec<String> = bodies
            .iter()
            .map(|b| scalar(b.as_mapping_get("id").unwrap()))
            .collect();
        let set: HashSet<String> = ids.iter().cloned().collect();
        assert_eq!(set.len(), ids.len(), "duplicate ids {ids:?}");
        set
    };
    let radio_ids = bodies("radioIDs", true);
    let contacts: Vec<&Yaml> = bodies("contacts", true);
    let lists = bodies("groupLists", false);
    let channels = bodies("channels", true);
    let zones = bodies("zones", false);
    let scans = bodies("scanLists", false);
    let (radio_set, contact_set, list_set, channel_set, scan_set) = (
        ids(&radio_ids),
        ids(&contacts),
        ids(&lists),
        ids(&channels),
        ids(&scans),
    );
    ids(&zones);

    let check = |what: &str, value: Option<&Yaml>, valid: &HashSet<String>| {
        let Some(value) = value else { return };
        if matches!(value, Yaml::Tagged(..)) {
            return; // `!default`
        }
        let id = scalar(value);
        assert!(valid.contains(&id), "{what} {id} is not defined\n{text}");
    };
    let check_all = |what: &str, value: Option<&Yaml>, valid: &HashSet<String>| {
        for item in value
            .map(|v| v.as_sequence().unwrap().as_slice())
            .unwrap_or_default()
        {
            check(what, Some(item), valid);
        }
    };
    check(
        "defaultID",
        get_key(root, "settings").and_then(|s| s.as_mapping_get("defaultID")),
        &radio_set,
    );
    for c in &channels {
        check("contact", c.as_mapping_get("contact"), &contact_set);
        check("groupList", c.as_mapping_get("groupList"), &list_set);
        check("radioId", c.as_mapping_get("radioId"), &radio_set);
        check("scanList", c.as_mapping_get("scanList"), &scan_set);
    }
    for l in &lists {
        check_all(
            "group list member",
            l.as_mapping_get("contacts"),
            &contact_set,
        );
    }
    for z in &zones {
        check_all("zone member", z.as_mapping_get("A"), &channel_set);
        check_all("zone member", z.as_mapping_get("B"), &channel_set);
    }
    for s in &scans {
        check_all(
            "scan list member",
            s.as_mapping_get("channels"),
            &channel_set,
        );
    }
}

/// A small codeplug that uses every kind of item and reference.
fn sample_codeplug() -> Codeplug {
    let mut repeater = dmr_channel("rpt", "Repeater", "439.5625");
    repeater.tx_frequency = mhz("434.5625");
    repeater.mode = Mode::Dmr(DmrSettings {
        timeslot: Timeslot::Two,
        color_code: ColorCode::new(7).unwrap(),
        talkgroup: Some(Id::new("tg9")),
        talkgroup_list: Some(Id::new("list")),
        radio_id: Some(Id::new("second")),
    });
    let mut simplex = fm_channel("sx", "Simplex", "146.52");
    simplex.scan.scan_list = Some(Id::new("scan"));
    Codeplug {
        channels: vec![repeater, simplex],
        zones: vec![zone("z", "Local", &["rpt", "sx"])],
        scan_lists: vec![ScanList {
            id: Id::new("scan"),
            name: "Scan".into(),
            channels: vec![Id::new("sx"), Id::new("rpt")],
            provenance: None,
            extras: Extras::new(),
        }],
        talkgroups: vec![talkgroup("tg9", "TG 9", 9)],
        talkgroup_lists: vec![TalkgroupList {
            id: Id::new("list"),
            name: "List".into(),
            talkgroups: vec![Id::new("tg9")],
            provenance: None,
            extras: Extras::new(),
        }],
        radio_ids: vec![
            radio_id("first", "Me", 1_234_567),
            radio_id("second", "Club", 7_654_321),
        ],
        ..Codeplug::default()
    }
}

#[test]
fn a_codeplug_from_another_format_round_trips_through_the_driver() {
    let original = sample_codeplug();
    let (text, diags) = generate_text(&original);
    assert_eq!(diags.count(Severity::Warning), 0, "{diags:?}");
    assert!(text.contains("radioId: id2\n"), "{text}");
    assert!(text.contains("scanList: scan1\n"), "{text}");
    let (back, _) = parse_text(&text);
    // Everything but the driver's own extras and the source survives.
    let plain = |cp: &Codeplug| {
        let mut cp = cp.clone();
        cp.extras.clear();
        cp.source = None;
        cp.channels.iter_mut().for_each(|c| c.extras.clear());
        canon(&cp)
    };
    assert_eq!(plain(&original), plain(&back));
}

#[test]
fn generated_ids_are_unique_and_stored_ids_are_reused() {
    let mut a = fm_channel("a", "A", "146.52");
    a.extras.insert(
        "radiofoundry".into(),
        [("id".to_string(), "ch2".to_string())].into(),
    );
    let b = fm_channel("b", "B", "146.54");
    let mut c = fm_channel("c", "C", "146.56");
    c.extras = a.extras.clone(); // the same stored id twice
    let (text, _) = generate_text(&codeplug_with(vec![a, b, c]));
    let ids: Vec<&str> = text
        .lines()
        .filter_map(|l| l.trim().strip_prefix("id: "))
        .collect();
    // `a` keeps ch2; `b` gets the first free number; the duplicate id is replaced.
    assert_eq!(ids, ["ch2", "ch1", "ch3"]);
}

// --- tones, values, quoting -------------------------------------------------------------------

#[test]
fn tones_are_written_the_way_qdmr_writes_them() {
    let mut c = fm_channel("a", "Tones", "146.52");
    c.mode = Mode::Fm(FmSettings {
        bandwidth: FmSettings::NARROW,
        squelch: Squelch::Percent(30),
        rx_tone: ctcss("88.5"),
        tx_tone: ctcss("67.0"),
    });
    let (text, diags) = one_channel(c.clone());
    assert!(
        text.contains("      rxTone: {ctcss: 88.5 Hz}\n      txTone: {ctcss: 67 Hz}\n"),
        "{text}"
    );
    assert!(text.contains("      bandwidth: Narrow\n      rxTone"));
    assert!(text.contains("      squelch: 3\n"));
    assert!(by_code(&diags, Code::ValueChanged).is_empty());
    for (tone, written) in [
        ("D023N", "{dcs: 23}"),
        ("D754I", "{dcs: -754}"),
        ("D007N", "{dcs: 7}"),
    ] {
        c.mode = Mode::Fm(FmSettings {
            bandwidth: FmSettings::WIDE,
            squelch: Squelch::Default,
            rx_tone: dcs(tone),
            tx_tone: None,
        });
        let (text, _) = one_channel(c.clone());
        assert!(
            text.contains(&format!("rxTone: {written}\n")),
            "{tone}: {text}"
        );
        assert!(!text.contains("txTone"), "no tone, no key");
        let (back, _) = parse_text(&text);
        assert_eq!(fm(&back.channels[0]).rx_tone, dcs(tone));
    }
}

#[test]
fn power_is_rounded_down_to_a_named_level_and_reported() {
    // The highest level whose estimated wattage (the editor's: Min 1, Low 2, Mid 5, High and Max
    // 10 W) does not exceed the request; below 1 W only Min is left.
    for (mw, level) in [
        (0, "Min"),
        (999, "Min"),
        (1000, "Min"),
        (1999, "Min"),
        (2000, "Low"),
        (4999, "Low"),
        (5000, "Mid"),
        (9999, "Mid"),
        (10_000, "High"),
        (25_000, "High"),
    ] {
        let mut c = fm_channel("a", "Power", "146.52");
        c.power = Power::Milliwatts(mw);
        let (text, diags) = one_channel(c);
        assert!(
            text.contains(&format!("      power: {level}\n")),
            "{mw}: {text}"
        );
        let changed = by_code(&diags, Code::ValueChanged);
        assert_eq!(changed.len(), 1, "{mw}");
        assert_eq!(changed[0].change.as_ref().unwrap().after, level);
        assert_eq!(changed[0].location.field.as_deref(), Some("power"));
    }
    // The default power, and a level kept from a read, need no report.
    let (text, diags) = one_channel(fm_channel("a", "Power", "146.52"));
    assert!(
        text.contains("      power: !default \"\"\n")
            && diags.iter().all(|d| d.code != Code::ValueChanged)
    );
    let mut kept = fm_channel("a", "Power", "146.52");
    kept.extras.insert(
        "radiofoundry".into(),
        [("power".to_string(), "High".to_string())].into(),
    );
    let (text, diags) = one_channel(kept.clone());
    assert!(text.contains("      power: High\n"));
    assert!(by_code(&diags, Code::ValueChanged).is_empty());
    // A level name that is not one is ignored, and a set power wins over the kept level.
    kept.extras.insert(
        "radiofoundry".into(),
        [("power".to_string(), "Huge".to_string())].into(),
    );
    assert!(one_channel(kept).0.contains("      power: !default \"\"\n"));
}

#[test]
fn timeouts_use_15_second_steps_rounded_down_and_have_no_off() {
    for (timeout, written, changed) in [
        (Timeout::Default, "!default \"\"", false),
        (Timeout::Off, "!default \"\"", true),
        (Timeout::Seconds(0), "!default \"\"", true),
        (Timeout::Seconds(10), "15 s", true),
        (Timeout::Seconds(15), "15 s", false),
        (Timeout::Seconds(44), "30 s", true),
        (Timeout::Seconds(60), "1 min", false),
        (Timeout::Seconds(90), "90 s", false),
        (Timeout::Seconds(180), "3 min", false),
        (Timeout::Seconds(100), "90 s", true),
        (Timeout::Seconds(9999), "3825 s", true),
    ] {
        let mut c = fm_channel("a", "Timeout", "146.52");
        c.tx_timeout = timeout;
        let (text, diags) = one_channel(c);
        assert!(
            text.contains(&format!("      timeout: {written}\n")),
            "{timeout:?}: {text}"
        );
        let reported = by_code(&diags, Code::ValueChanged);
        assert_eq!(!reported.is_empty(), changed, "{timeout:?}: {reported:?}");
        if changed {
            assert_eq!(reported[0].location.field.as_deref(), Some("tx_timeout"));
        }
    }
}

#[test]
fn frequencies_off_the_10_hz_grid_are_rounded_and_reported() {
    let mut c = fm_channel("a", "Fine", "146.52");
    c.rx_frequency = Frequency::from_hz(146_520_004);
    c.tx_frequency = Frequency::from_hz(146_520_005);
    let (text, diags) = one_channel(c);
    assert!(text.contains("rxFrequency: 146.52 MHz\n"), "{text}");
    assert!(text.contains("txFrequency: 146.52001 MHz\n"), "{text}");
    let changed = by_code(&diags, Code::ValueChanged);
    assert_eq!(changed.len(), 2);
    assert_eq!(changed[0].change.as_ref().unwrap().before, "146.520004 MHz");
    assert_eq!(changed[0].change.as_ref().unwrap().after, "146.52 MHz");
    // Exact frequencies are written without padding zeros.
    for (f, written) in [
        ("146.5", "146.5 MHz"),
        ("446", "446 MHz"),
        ("1296.1", "1296.1 MHz"),
        ("439.56255", "439.56255 MHz"),
    ] {
        assert!(
            one_channel(fm_channel("a", "F", f))
                .0
                .contains(&format!("rxFrequency: {written}\n")),
            "{f}"
        );
    }
}

#[test]
fn squelch_is_rounded_to_a_level_and_zero_is_not_used() {
    for (squelch, written, changed) in [
        (Squelch::Default, "!default \"\"", false),
        (Squelch::Percent(10), "1", false),
        (Squelch::Percent(100), "10", false),
        (Squelch::Percent(25), "3", true),
        (Squelch::Percent(24), "2", true),
        (Squelch::Percent(0), "1", true),
        (Squelch::Percent(3), "1", true),
    ] {
        let mut c = fm_channel("a", "Squelch", "146.52");
        c.mode = Mode::Fm(FmSettings {
            bandwidth: FmSettings::WIDE,
            squelch,
            rx_tone: None,
            tx_tone: None,
        });
        let (text, diags) = one_channel(c);
        assert!(
            text.contains(&format!("      squelch: {written}\n")),
            "{squelch:?}: {text}"
        );
        assert_eq!(
            !by_code(&diags, Code::ValueChanged).is_empty(),
            changed,
            "{squelch:?}"
        );
    }
}

#[test]
fn tx_permit_is_written_for_qdmr_and_reported_once_because_the_editor_drops_it() {
    let mut chans = Vec::new();
    for (i, permit) in [
        TxPermit::Always,
        TxPermit::ChannelFree,
        TxPermit::DifferentTone,
        TxPermit::DifferentColorCode,
    ]
    .into_iter()
    .enumerate()
    {
        let mut c = fm_channel(&format!("c{i}"), &format!("Chan {i}"), "146.52");
        c.tx_permit = permit;
        chans.push(c);
    }
    let mut d = dmr_channel("d", "Digital", "440");
    d.tx_permit = TxPermit::SameColorCode;
    chans.push(d);
    let (text, diags) = generate_text(&codeplug_with(chans));
    let admits: Vec<&str> = text
        .lines()
        .filter_map(|l| l.trim().strip_prefix("admit: "))
        .collect();
    // Different color code has no qdmr word and becomes "Free" (more restrictive, reported).
    assert_eq!(admits, ["Always", "Free", "Tone", "Free", "ColorCode"]);
    let changed = by_code(&diags, Code::ValueChanged);
    assert_eq!(changed.len(), 2, "{changed:?}");
    assert!(
        changed
            .iter()
            .any(|d| d.message.contains("ignores the TX admit")
                && d.message.contains("4 channel(s)"))
    );
    assert!(
        changed
            .iter()
            .any(|d| d.location.field.as_deref() == Some("tx_permit"))
    );
}

#[test]
fn dmr_channels_write_contact_list_and_radio_id_references() {
    let mut codeplug = sample_codeplug();
    let (text, diags) = generate_text(&codeplug);
    assert!(
        diags.iter().all(|d| d.severity == Severity::Info),
        "{diags:?}"
    );
    assert!(text.contains("      colorCode: 7\n      timeSlot: TS2\n      radioId: id2\n      groupList: grp1\n      contact: cont1\n"), "{text}");
    assert!(text.contains("radioIDs:\n  - dmr: {id: id1, name: Me, number: 1234567}\n  - dmr: {id: id2, name: Club, number: 7654321}\n"));

    // The radio's own ID (the first) is `!default`; a channel with no talkgroup has no contact.
    if let Mode::Dmr(d) = &mut codeplug.channels[0].mode {
        d.radio_id = Some(Id::new("first"));
        d.talkgroup = None;
        d.talkgroup_list = None;
    }
    let (text, _) = generate_text(&codeplug);
    assert!(
        text.contains("      radioId: !default \"\"\n      power:"),
        "{text}"
    );
    assert!(!text.contains("contact: cont") && !text.contains("groupList:"));
}

#[test]
fn names_with_yaml_syntax_survive_a_round_trip_exactly() {
    let names = [
        "Rep #1",
        "a: b",
        "say \"hi\"",
        "it's",
        " leading",
        "trailing ",
        "12345",
        "0201",
        "1.50",
        "true",
        "No",
        "null",
        "~",
        "- dash",
        "{x}",
        "[x]",
        "a, b",
        "*star",
        "&amp",
        "!bang",
        "%pct",
        "@at",
        "|pipe",
        ">gt",
        "back\\slash",
        "Café Ünï ☃",
        "日本語",
        "2m Simplex",
        "RMHAM",
    ];
    let channels: Vec<Channel> = names
        .iter()
        .enumerate()
        .map(|(i, n)| fm_channel(&format!("c{i}"), n, "146.52"))
        .collect();
    let (text, diags) = generate_text(&codeplug_with(channels));
    assert!(by_code(&diags, Code::NameTruncated).is_empty(), "{diags:?}");
    let (back, _) = parse_text(&text);
    let back_names: Vec<&str> = back.channels.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(back_names, names);
    // And an independent YAML reader agrees about the text.
    let docs = Yaml::load_from_str(&text).unwrap();
    let written: Vec<String> = docs[0]
        .as_mapping_get("channels")
        .unwrap()
        .as_sequence()
        .unwrap()
        .iter()
        .map(|e| {
            scalar(
                e.as_mapping()
                    .unwrap()
                    .values()
                    .next()
                    .unwrap()
                    .as_mapping_get("name")
                    .unwrap(),
            )
        })
        .collect();
    assert_eq!(written, names);
    // Names in flow maps (contacts, zones, lists) are quoted the same way.
    let mut cp = Codeplug::default();
    cp.talkgroups.push(talkgroup("t", "TG: #1, [x]", 5));
    cp.zones.push(zone("z", "Z {1}", &[]));
    let (text, _) = generate_text(&cp);
    let (back, _) = parse_text(&text);
    assert_eq!(back.talkgroups[0].name, "TG: #1, [x]");
    assert_eq!(back.zones[0].name, "Z {1}");
}

#[test]
fn control_characters_empty_names_and_long_names_are_fixed_and_reported() {
    let long = fm_channel("long", "Seventeen chars 17", "146.52");
    let lines = fm_channel("lines", "Two\nlines\there", "146.54");
    let empty = fm_channel("empty", "", "146.56");
    let twin_a = fm_channel("t1", "Twin", "146.58");
    let twin_b = fm_channel("t2", "Twin", "146.60");
    let (text, diags) = generate_text(&codeplug_with(vec![long, lines, empty, twin_a, twin_b]));
    let (back, _) = parse_text(&text);
    let names: Vec<&str> = back.channels.iter().map(|c| c.name.as_str()).collect();
    // Names need not be unique: references are by id, so twins are left alone.
    assert_eq!(
        names,
        [
            "Seventeen chars ",
            "Two lines here",
            "Channel 3",
            "Twin",
            "Twin"
        ]
    );
    assert_eq!(by_code(&diags, Code::NameTruncated).len(), 1);
    assert_eq!(by_code(&diags, Code::NameRenamed).len(), 2);
    assert!(
        by_code(&diags, Code::NameTruncated)[0]
            .message
            .contains("16 characters")
    );
}

#[test]
fn radio_id_names_are_cut_to_eight_characters() {
    let mut cp = Codeplug::default();
    cp.radio_ids.push(radio_id("r", "N0CALL-LONG", 1_234_567));
    let (text, diags) = generate_text(&cp);
    assert!(text.contains("name: N0CALL-L, number: 1234567"), "{text}");
    let truncated = by_code(&diags, Code::NameTruncated);
    assert_eq!(truncated.len(), 1);
    assert!(truncated[0].message.contains("8 characters"));
}

// --- limits and unsupported data ---------------------------------------------------------------

#[test]
fn frequencies_the_editor_cannot_store_are_written_with_a_warning() {
    let mut repeater = fm_channel("a", "23cm Rptr", "1283.0125");
    repeater.tx_frequency = mhz("1271.0125");
    let mut crossband = fm_channel("b", "Cross", "446.0");
    crossband.tx_frequency = mhz("1282.0");
    let cp = codeplug_with(vec![
        repeater,
        crossband,
        fm_channel("c", "Top", "999.99999"),
    ]);
    let (text, diags) = generate_text(&cp);
    assert!(text.contains("rxFrequency: 1283.0125 MHz") && text.contains("txFrequency: 1282 MHz"));
    let found = by_code(&diags, Code::FrequencyUnsupported);
    let fields: Vec<_> = found
        .iter()
        .map(|d| {
            assert_eq!(d.severity, Severity::Warning);
            (
                d.location.item.as_ref().unwrap().name.as_str(),
                d.location.field.as_deref().unwrap(),
            )
        })
        .collect();
    // One warning per channel; 999.99999 MHz is the highest the editor stores.
    assert_eq!(
        fields,
        [("23cm Rptr", "rx_frequency"), ("Cross", "tx_frequency")]
    );
    // Plain qdmr has no such limit.
    let mut diags = Diagnostics::new();
    drivers::find("qdmr")
        .unwrap()
        .generate(&cp, &GenerateOptions::default(), &mut diags)
        .unwrap();
    assert!(by_code(&diags, Code::FrequencyUnsupported).is_empty());
}

#[test]
fn am_and_frequency_less_channels_are_left_out() {
    let mut am = fm_channel("am", "Airband", "121.5");
    am.mode = Mode::Am(Default::default());
    let mut none = fm_channel("none", "Nothing", "146.52");
    none.rx_frequency = Frequency::from_hz(0);
    let mut no_tx = fm_channel("notx", "No TX", "146.52");
    no_tx.tx_frequency = Frequency::from_hz(0);
    let mut rx_only = fm_channel("rxo", "RX only", "146.52");
    rx_only.tx_frequency = Frequency::from_hz(0);
    rx_only.rx_only = true;
    let ok = fm_channel("ok", "Fine", "146.52");
    let mut cp = codeplug_with(vec![am, none, no_tx, rx_only, ok]);
    cp.zones.push(zone("z", "All", &["am", "ok", "rxo"]));
    let (text, diags) = generate_text(&cp);
    let dropped = by_code(&diags, Code::ItemDropped);
    assert_eq!(dropped.len(), 3, "{dropped:?}");
    assert!(
        dropped
            .iter()
            .all(|d| d.severity == Severity::Error && d.help.is_some())
    );
    assert!(dropped[0].message.contains("Airband") && dropped[0].message.contains("AM"));
    let (back, _) = parse_text(&text);
    let names: Vec<&str> = back.channels.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["RX only", "Fine"]);
    // A receive-only channel without a TX frequency gets its RX frequency there (and it
    // stays receive only).
    assert_eq!(back.channels[0].tx_frequency, back.channels[0].rx_frequency);
    assert!(back.channels[0].rx_only);
    assert_eq!(by_code(&diags, Code::ValueChanged).len(), 1);
    // The zone lost the AM channel.
    assert_eq!(by_code(&diags, Code::ReferenceDropped).len(), 1);
    assert_eq!(back.zones[0].channels.len(), 2);
}

#[test]
fn over_limit_items_are_left_out_and_named() {
    let members: Vec<String> = (0..90).map(|c| format!("c{c}")).collect();
    let members: Vec<&str> = members.iter().map(String::as_str).collect();
    let cp = Codeplug {
        channels: (0..1100)
            .map(|i| fm_channel(&format!("c{i}"), &format!("Ch {i}"), "146.52"))
            .collect(),
        talkgroups: (0..1030)
            .map(|i| talkgroup(&format!("t{i}"), &format!("TG {i}"), i + 1))
            .collect(),
        talkgroup_lists: (0..80)
            .map(|i| TalkgroupList {
                id: Id::new(format!("l{i}")),
                name: format!("List {i}"),
                talkgroups: (0..40).map(|t| Id::new(format!("t{t}"))).collect(),
                provenance: None,
                extras: Extras::new(),
            })
            .collect(),
        zones: (0..70)
            .map(|i| zone(&format!("z{i}"), &format!("Zone {i}"), &members))
            .collect(),
        ..Codeplug::default()
    };
    let (text, diags) = generate_text(&cp);
    let (back, _) = parse_text(&text);
    assert_eq!(back.channels.len(), 1024);
    assert_eq!(back.talkgroups.len(), 1024);
    assert_eq!(back.talkgroup_lists.len(), 76);
    assert_eq!(back.zones.len(), 68);
    assert!(
        back.talkgroup_lists
            .iter()
            .all(|l| l.talkgroups.len() == 32)
    );
    assert!(back.zones.iter().all(|z| z.channels.len() == 80));
    let dropped = by_code(&diags, Code::ItemDropped);
    assert_eq!(dropped.len(), 4, "{dropped:?}");
    for (noun, max, count) in [
        ("channel", 1024, 76),
        ("talkgroup", 1024, 6),
        ("talkgroup list", 76, 4),
        ("zone", 68, 2),
    ] {
        let d = dropped
            .iter()
            .find(|d| d.message.contains(&format!("{max} {noun}s")))
            .unwrap();
        assert!(
            d.message
                .contains(&format!("the last {count} were left out")),
            "{}",
            d.message
        );
        assert!(d.message.contains("and") || count <= 8);
        assert!(d.help.is_some());
    }
    // Members beyond a list's capacity are reported once per list, with a reference warning.
    let refs = by_code(&diags, Code::ReferenceDropped);
    assert_eq!(refs.len(), 76 + 68);
    assert!(refs.iter().all(|d| d.severity == Severity::Warning));
}

#[test]
fn dangling_model_references_are_dropped_with_a_report() {
    let mut c = dmr_channel("d", "Digital", "440");
    if let Mode::Dmr(m) = &mut c.mode {
        m.talkgroup = Some(Id::new("missing-tg"));
        m.talkgroup_list = Some(Id::new("missing-list"));
        m.radio_id = Some(Id::new("missing-id"));
    }
    c.scan.scan_list = Some(Id::new("missing-scan"));
    let (text, diags) = one_channel(c);
    assert_eq!(
        by_code(&diags, Code::ReferenceDropped).len(),
        4,
        "{diags:?}"
    );
    assert!(
        !text.contains("contact:") && !text.contains("groupList:") && !text.contains("scanList:")
    );
    assert!(text.contains("radioId: !default"));
}

#[test]
fn scan_lists_are_written_for_qdmr_and_reported_as_ignored_by_the_editor() {
    let (text, diags) = generate_text(&sample_codeplug());
    assert!(
        text.contains("scanLists:\n  - {id: scan1, name: Scan, channels: [ch2, ch1]}\n"),
        "{text}"
    );
    let info = by_code(&diags, Code::DataNotWritten);
    assert_eq!(info.len(), 1);
    assert_eq!(info[0].severity, Severity::Info);
    assert!(
        info[0].message.contains("ignores scan lists") && info[0].message.contains("1 scan list")
    );
    // No scan lists: no section and no message.
    let (text, diags) = one_channel(fm_channel("a", "A", "146.52"));
    assert!(!text.contains("scanLists") && diags.is_empty());
}

#[test]
fn an_empty_codeplug_is_a_valid_file() {
    let (text, diags) = generate_text(&Codeplug::default());
    assert!(diags.is_empty());
    assert_eq!(
        text,
        "---\nversion: 0.15.1\nsettings: {}\nradioIDs: []\ncontacts: []\ngroupLists: []\nchannels: []\nzones: []\n...\n"
    );
    assert_independent_read_loose(&text);
    let (back, _) = parse_text(&text);
    assert_eq!(back.counts(), Codeplug::default().counts());
}

fn assert_independent_read_loose(text: &str) {
    assert_eq!(Yaml::load_from_str(text).unwrap().len(), 1);
}

#[test]
fn unreadable_kept_data_is_reported_not_written() {
    let mut c = fm_channel("a", "A", "146.52");
    c.extras.insert(
        "radiofoundry".into(),
        [
            ("aprs".to_string(), "{unclosed".to_string()),
            ("id".to_string(), "ch5".to_string()),
        ]
        .into(),
    );
    let (text, diags) = one_channel(c);
    assert!(!text.contains("unclosed") && text.contains("id: ch5"));
    let d = by_code(&diags, Code::DataNotWritten);
    assert_eq!(d.len(), 1);
    assert!(d[0].message.contains("aprs"));
}

#[test]
fn kept_data_is_written_back_after_the_modeled_sections() {
    let (cp, _) = parse_ok(&fixture("qdmr/enumerate.yaml"));
    let (text, _) = generate_text(&cp);
    let order: Vec<usize> = ["\nzones:", "\nscanLists:", "\npositioning:"]
        .iter()
        .map(|k| text.find(k).unwrap_or_else(|| panic!("{k} missing")))
        .collect();
    assert!(order.windows(2).all(|w| w[0] < w[1]));
    // Channel keys plungle does not model come back; so does a settings entry.
    assert!(text.contains("      roaming: !default \"\"\n"));
    assert!(text.contains("      vox: 0\n"));
    assert!(text.contains("  tot: 60") || text.contains("tot: 60"));
    // 0.11-style `analog:` is written as `fm:`.
    assert!(!text.contains("analog:") && !text.contains("digital:"));
}

// --- garbage input -----------------------------------------------------------------------------

fn fatal(files: &FileSet) -> (Fatal, Diagnostics) {
    let (result, diags) = parse(files);
    (result.expect_err("parse fails"), diags)
}

#[test]
fn input_that_is_not_a_qdmr_file_is_fatal_with_a_helpful_message() {
    // No YAML file at all.
    let mut csv = FileSet::new();
    csv.put("Channels.csv", b"a,b\n".to_vec());
    let (e, _) = fatal(&csv);
    assert_eq!(e.0.code, Code::MissingFile);
    assert!(e.0.help.as_deref().unwrap().contains("qdmr YAML"));
    assert_eq!(fatal(&FileSet::new()).0.0.code, Code::MissingFile);

    for (what, text) in [
        ("empty", ""),
        ("comment only", "# nothing here\n"),
        (
            "plain text",
            "this is just some text, not yaml: really: no\n",
        ),
        ("a list", "- a\n- b\n"),
        ("a scalar", "hello\n"),
        ("a mapping without channels", "name: x\nversion: 1\n"),
        ("two documents", "---\nchannels: []\n---\nchannels: []\n"),
        ("an anchor", "channels: &a []\nzones: *a\n"),
        ("a tab", "channels:\n\t- a\n"),
        ("unterminated quote", "channels: \"abc\n"),
        ("a complex key", "? [a, b]\n: c\nchannels: []\n"),
    ] {
        let (e, _) = fatal(&files_with("codeplug.yaml", text));
        assert_eq!(e.0.code, Code::WrongFormat, "{what}");
        assert_eq!(e.0.severity, Severity::Error);
        assert!(e.0.help.is_some(), "{what}");
        assert_eq!(e.0.location.file.as_deref(), Some("codeplug.yaml"));
    }
}

#[test]
fn binary_and_huge_and_deeply_nested_input_is_refused_without_panicking() {
    let (e, _) = fatal(&files_with(
        "codeplug.yaml",
        "channels: []\u{0}\u{0}\u{1}binary",
    ));
    assert_eq!(e.0.code, Code::NotText);

    let mut huge = b"channels: []\n#".to_vec();
    huge.resize(17 * 1024 * 1024, b'x');
    let mut files = FileSet::new();
    files.put("codeplug.yaml", huge);
    let (e, _) = fatal(&files);
    assert!(e.0.message.contains("too large"), "{}", e.0.message);

    let flow_depth = 200_000;
    let deep = format!(
        "channels: {}{}\n",
        "[".repeat(flow_depth),
        "]".repeat(flow_depth)
    );
    assert_eq!(
        fatal(&files_with("codeplug.yaml", &deep)).0.0.code,
        Code::WrongFormat
    );
    // Deep enough for the YAML parser, too deep for the codeplug reader.
    let deep = format!("channels: {}{}\n", "[".repeat(30), "]".repeat(30));
    let (e, _) = fatal(&files_with("codeplug.yaml", &deep));
    assert!(e.0.message.contains("nested too deeply"), "{}", e.0.message);

    // Block nesting, one level per line.
    let mut block = String::from("channels:\n");
    for depth in 1..400 {
        block.push_str(&format!("{}- a:\n", " ".repeat(depth)));
    }
    let (e, _) = fatal(&files_with("codeplug.yaml", &block));
    assert_eq!(e.0.code, Code::WrongFormat);

    // Wide but shallow input is fine, within the size limit.
    let many: String = std::iter::once("channels:\n".to_string())
        .chain(
            (0..20_000).map(|i| format!("  - fm: {{id: c{i}, name: N{i}, rxFrequency: 146.52}}\n")),
        )
        .collect();
    let (cp, _) = parse_text(&many);
    assert_eq!(cp.channels.len(), 20_000);
    let (text, diags) = generate_text(&cp);
    assert_eq!(by_code(&diags, Code::ItemDropped).len(), 1);
    assert_eq!(parse_text(&text).0.channels.len(), 1024);
}

#[test]
fn corrupted_and_truncated_files_never_panic() {
    for path in QDMR_FILES.into_iter().chain(RF_FILES) {
        let bytes = std::fs::read(format!("{FIXTURES}/{path}")).unwrap();
        let try_bytes = |data: Vec<u8>| {
            let mut files = FileSet::new();
            files.put("codeplug.yaml", data);
            if let (Ok(cp), _) = parse(&files) {
                let _ = generate(&cp);
            }
        };
        for length in (0..=bytes.len()).filter(|n| n % 101 == 0 || *n + 3 >= bytes.len()) {
            try_bytes(bytes[..length].to_vec());
        }
        for replacement in [b'"', b':', b'{', b']', b'-', b'#', b'!', b'&', b'\t', 0xFF] {
            for position in (0..bytes.len()).step_by(211) {
                let mut damaged = bytes.clone();
                damaged[position] = replacement;
                try_bytes(damaged);
            }
        }
    }
}

#[test]
fn elements_of_the_wrong_shape_are_skipped_with_diagnostics() {
    let text = "---
radioIDs: [a, {b: c}, {dmr: {id: i, name: X, number: nine}}, {dmr: {id: j, name: Y, number: 5}}]
contacts: [42, {dmr: {name: No number}}, {dtmf: {id: d1, name: Pizza, number: '5551234'}}, {other: {}}]
groupLists: [x, {id: g, name: Fine, contacts: tg}]
channels: [3, {fm: 4}, {dmr: {name: Ok, rxFrequency: 440.1, colorCode: 99, timeSlot: TS9}}]
zones: [z, {name: Z, A: notalist}]
scanLists: [s]
";
    let (cp, diags) = parse_text(text);
    assert_eq!(cp.radio_ids.len(), 1);
    assert_eq!(cp.talkgroups.len(), 0);
    assert_eq!(cp.channels.len(), 1);
    assert_eq!(dmr(&cp.channels[0]).color_code.value(), 1);
    assert_eq!(dmr(&cp.channels[0]).timeslot, Timeslot::One);
    assert_eq!(cp.zones.len(), 1);
    assert!(
        by_code(&diags, Code::RecordSkipped).len() >= 8,
        "{diags:#?}"
    );
    // The DTMF contact is kept for the same driver and survives.
    assert!(
        extra(&cp.extras, "contacts.dtmf")
            .unwrap()
            .contains("Pizza")
    );
    let (text, _) = generate_text(&cp);
    assert!(
        text.contains("  - dtmf: {id: cont1, name: Pizza, number: \"5551234\"}\n"),
        "{text}"
    );
}
