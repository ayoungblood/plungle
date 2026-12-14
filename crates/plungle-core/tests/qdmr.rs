//! Tests of the plain qdmr YAML driver (`qdmr`).
//!
//! It shares its code with the `radiofoundry` driver (see tests/radiofoundry.rs, which covers
//! the format in depth); these tests cover what differs: no limits, scan lists, TX admit, AM
//! channels, squelch 0 as "open", timeouts in plain seconds, and telling the two programs'
//! files apart. Fixtures: `fixtures/qdmr/` (real qdmr 0.11.2 exports) and
//! `fixtures/radiofoundry/` (hand-written RadioFoundry examples, not CPS exports).

// Integration tests are outside `cfg(test)`, so clippy.toml's allowances do not apply.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use plungle_core::diagnostics::{Code, Diagnostic, Diagnostics, Fatal, Severity};
use plungle_core::drivers::{self, Detection, Driver, GenerateOptions, ParseOptions};
use plungle_core::model::{
    AmSettings, CallType, Channel, ChannelScan, Codeplug, DmrSettings, Extras, FmSettings, Id,
    Mode, RadioId, ScanList, Talkgroup, TalkgroupList, TxPermit, Zone,
};
use plungle_core::ops;
use plungle_core::package::FileSet;
use plungle_core::values::{
    ColorCode, DmrNumber, Frequency, Power, Squelch, Timeout, Timeslot, Tone,
};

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

// --- helpers ---------------------------------------------------------------------------------

fn driver() -> &'static dyn Driver {
    drivers::find("qdmr").expect("driver is registered")
}

fn radiofoundry() -> &'static dyn Driver {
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
    files_with(path.rsplit('/').next().unwrap(), &fixture_text(path))
}

fn parse_with(d: &dyn Driver, files: &FileSet) -> (Result<Codeplug, Fatal>, Diagnostics) {
    let mut diags = Diagnostics::new();
    let result = d.parse(files, &ParseOptions::default(), &mut diags);
    (result, diags)
}

fn parse_ok(files: &FileSet) -> (Codeplug, Diagnostics) {
    let (result, diags) = parse_with(driver(), files);
    (result.expect("parse succeeds"), diags)
}

fn parse_text(text: &str) -> (Codeplug, Diagnostics) {
    parse_ok(&files_with("codeplug.yaml", text))
}

fn generate_with(d: &dyn Driver, codeplug: &Codeplug) -> (String, Diagnostics) {
    let mut diags = Diagnostics::new();
    let files = d
        .generate(codeplug, &GenerateOptions::default(), &mut diags)
        .expect("generate succeeds");
    assert_eq!(files.len(), 1, "one output file");
    let text = String::from_utf8(
        files
            .get("codeplug.yaml")
            .expect("codeplug.yaml")
            .bytes
            .clone(),
    )
    .expect("UTF-8");
    (text, diags)
}

fn generate_text(codeplug: &Codeplug) -> (String, Diagnostics) {
    generate_with(driver(), codeplug)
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

fn extra<'a>(extras: &'a Extras, key: &str) -> Option<&'a str> {
    extras.get("qdmr")?.get(key).map(String::as_str)
}

fn mhz(text: &str) -> Frequency {
    Frequency::parse_mhz(text).unwrap()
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

fn am_channel(id: &str, name: &str, rx: &str) -> Channel {
    let mut c = fm_channel(id, name, rx);
    c.mode = Mode::Am(AmSettings {
        squelch: Squelch::Default,
    });
    c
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

fn codeplug_with(channels: Vec<Channel>) -> Codeplug {
    Codeplug {
        channels,
        ..Codeplug::default()
    }
}

/// The YAML of one channel written by the qdmr driver, with its diagnostics.
fn one_channel(c: Channel) -> (String, Diagnostics) {
    generate_text(&codeplug_with(vec![c]))
}

// --- registration and detection --------------------------------------------------------------

#[test]
fn driver_is_registered_after_radiofoundry_without_limits() {
    let info = driver().info();
    assert_eq!(info.id, "qdmr");
    assert_eq!(info.name, "qdmr YAML codeplug");
    assert_eq!(info.cps, "qdmr 0.15 / dmrconf (extensible YAML codeplug)");
    assert!(info.can_parse && info.can_generate);
    assert_eq!(info.files, ["codeplug.yaml"]);
    assert!(info.radios.last().unwrap().contains("dm3mat.darc.de"));
    assert!(!info.export_instructions.is_empty() && !info.import_instructions.is_empty());
    // No limit of any kind is claimed; an empty range list means "unknown".
    let l = &info.limits;
    assert!(l.frequency_ranges.is_empty());
    assert_eq!(l.modes.len(), 3);
    for limit in [
        l.channels,
        l.channel_name_len,
        l.zones,
        l.zone_name_len,
        l.channels_per_zone,
        l.scan_lists,
        l.scan_list_name_len,
        l.channels_per_scan_list,
        l.talkgroups,
        l.talkgroup_name_len,
        l.talkgroup_lists,
        l.talkgroup_list_name_len,
        l.talkgroups_per_list,
        l.radio_ids,
        l.radio_id_name_len,
    ] {
        assert_eq!(limit, None);
    }
    let ids: Vec<&str> = drivers::all().iter().map(|d| d.info().id).collect();
    let rf = ids.iter().position(|id| *id == "radiofoundry").unwrap();
    assert_eq!(ids.get(rf + 1), Some(&"qdmr"));
}

#[test]
fn each_driver_is_certain_about_its_own_files_and_likely_about_the_others() {
    for path in QDMR_FILES {
        assert_eq!(
            driver().detect(&fixture(path)),
            Detection::Certain,
            "{path}"
        );
        assert_eq!(
            radiofoundry().detect(&fixture(path)),
            Detection::Likely,
            "{path}"
        );
    }
    for path in RF_FILES {
        assert_eq!(
            radiofoundry().detect(&fixture(path)),
            Detection::Certain,
            "{path}"
        );
        assert_eq!(driver().detect(&fixture(path)), Detection::Likely, "{path}");
    }
    // Without a version line the two cannot be told apart: both are likely.
    let loose = files_with("x.yml", "radioIDs: []\nchannels: []\n");
    assert_eq!(driver().detect(&loose), Detection::Likely);
    assert_eq!(radiofoundry().detect(&loose), Detection::Likely);
    for unrelated in ["name: just a mapping\n", "channels: []\n", "- a\n- b\n"] {
        let files = files_with("x.yaml", unrelated);
        assert_eq!(driver().detect(&files), Detection::No, "{unrelated:?}");
    }
    let wrong_extension = files_with("codeplug.txt", &fixture_text(QDMR_FILES[0]));
    assert_eq!(driver().detect(&wrong_extension), Detection::No);
    assert_eq!(driver().detect(&FileSet::new()), Detection::No);
    for other in drivers::all()
        .iter()
        .filter(|d| !["radiofoundry", "qdmr"].contains(&d.info().id))
    {
        assert_eq!(other.detect(&fixture(QDMR_FILES[0])), Detection::No);
    }
}

#[test]
fn auto_detection_picks_the_program_the_file_came_from() {
    let best = |path: &str| ops::detect(&fixture(path)).first().unwrap().driver;
    for path in QDMR_FILES {
        assert_eq!(best(path), "qdmr", "{path}");
    }
    for path in RF_FILES {
        assert_eq!(best(path), "radiofoundry", "{path}");
    }
    // A tie goes to the driver registered first.
    let loose = files_with("x.yml", "radioIDs: []\nchannels: []\n");
    assert_eq!(ops::detect(&loose).first().unwrap().driver, "radiofoundry");
}

// --- parsing ---------------------------------------------------------------------------------

#[test]
fn parses_the_qdmr_exports_with_scan_lists_and_admit() {
    let (cp, diags) = parse_ok(&fixture("qdmr/basic.yaml"));
    assert_eq!(cp.source.as_deref(), Some("qdmr"));
    assert_eq!(cp.channels.len(), 12);
    assert_eq!(cp.talkgroups.len(), 14);
    assert_eq!(cp.talkgroup_lists.len(), 2);
    assert_eq!(cp.scan_lists.len(), 2);
    assert_eq!(cp.radio_ids.len(), 1);
    assert_eq!(diags.count(Severity::Error), 0, "{diags:?}");
    // `scanListRef` is read, and the scan list has its members.
    let list = channel(&cp, "VA Rep T>T").scan.scan_list.as_ref().unwrap();
    let list = cp.scan_lists.iter().find(|s| &s.id == list).unwrap();
    assert_eq!(
        (list.name.as_str(), list.channels.len()),
        ("VHF Repeater", 6)
    );
    // `ring` is the talkgroup's alert; admit is read (Free, ColorCode).
    let ring = cp
        .talkgroups
        .iter()
        .find(|t| t.name == "BM Colorado Ring")
        .unwrap();
    assert!(ring.alert);
    assert_eq!(
        channel(&cp, "UD S1CC1 TXAcfree").tx_permit,
        TxPermit::ChannelFree
    );
    assert_eq!(
        channel(&cp, "UD S2CC15 TXAcc").tx_permit,
        TxPermit::SameColorCode
    );
    // Settings are kept, and nothing says the file's data is ignored.
    assert_eq!(extra(&cp.extras, "settings.micLevel"), Some("3"));
    assert_eq!(extra(&cp.extras, "version"), Some("0.11.2"));
    assert!(diags.iter().all(|d| d.code != Code::DataNotWritten));
}

#[test]
fn parses_enumerate_squelch_zero_as_open_timeouts_and_long_names() {
    let (cp, diags) = parse_ok(&fixture("qdmr/enumerate.yaml"));
    assert_eq!(cp.channels.len(), 36);
    assert_eq!(cp.talkgroups.len(), 7);
    // The two things with number 0 cannot be DMR IDs.
    assert_eq!(by_code(&diags, Code::RecordSkipped).len(), 2);
    assert_eq!(
        fm(channel(&cp, "Squelch Open")).squelch,
        Squelch::Percent(0)
    );
    assert_eq!(
        fm(channel(&cp, "Squelch 10")).squelch,
        Squelch::Percent(100)
    );
    assert_eq!(channel(&cp, "TXTOT Off").tx_timeout, Timeout::Off);
    assert_eq!(channel(&cp, "TXTOT 999s").tx_timeout, Timeout::Seconds(999));
    // Names are not cut to RadioFoundry's 16 characters.
    assert_eq!(channel(&cp, "Roaming Zone Default").name.len(), 20);
    assert!(
        cp.talkgroups
            .iter()
            .any(|t| t.name == "VERYLONGGROUPNAMESOLONGHOLYCOW")
    );
    assert_eq!(
        channel(&cp, "Tx Admit Tone").tx_permit,
        TxPermit::DifferentTone
    );
    // Roaming and positioning have no model field and are kept for qdmr.
    assert!(extra(&cp.extras, "positioning").is_some());
    assert!(extra(&channel(&cp, "Roaming Zone Default").extras, "roaming").is_some());
}

#[test]
fn reads_the_radiofoundry_examples_and_keeps_the_editor_block() {
    for path in RF_FILES {
        let (cp, diags) = parse_ok(&fixture(path));
        assert!(!cp.channels.is_empty(), "{path}");
        assert_eq!(diags.count(Severity::Error), 0, "{path}: {diags:?}");
        assert!(extra(&cp.extras, "radioFoundry").is_some(), "{path}");
        // A qdmr round trip keeps the block (qdmr ignores it) and the channel ids it names.
        let (text, _) = generate_text(&cp);
        assert!(text.contains("\nradioFoundry:"), "{path}");
        assert!(text.contains("id: ch1"), "{path}");
    }
    let (cp, _) = parse_ok(&fixture(RF_FILES[0]));
    assert!(channel(&cp, "Ham Trunk").rx_only);
}

#[test]
fn reads_old_and_new_spellings() {
    let text = "version: 0.12.1\n\
        radioIDs:\n  - dmr: {id: id1, name: ME, number: 1234567}\n\
        contacts:\n  - dmr: {id: cont1, name: TG, type: GroupCall, number: 9}\n\
        scanLists:\n  - {id: scan1, name: S, channels: [ch1, ch2]}\n\
        channels:\n\
        \x20 - fm:\n      id: ch1\n      name: One\n      rxFrequency: 146.52 MHz\n      txFrequency: 146.52\n      \
        scanList: scan1\n      rxTone: {dcs: i037}\n      txTone: {ctcss: 67.0 Hz}\n      vox: off\n      timeout: infinite\n      squelch: 0\n\
        \x20 - digital:\n      id: ch2\n      name: Two\n      rxFrequency: 439.5625\n      txFrequency: 431.9625\n      \
        scanListRef: scan1\n      radioID: id1\n      contact: cont1\n      timeout: 0\n";
    let (cp, diags) = parse_text(text);
    assert_eq!(diags.count(Severity::Warning), 0, "{diags:?}");
    assert_eq!(cp.scan_lists[0].channels.len(), 2);
    let one = channel(&cp, "One");
    assert_eq!(one.tx_timeout, Timeout::Off);
    assert_eq!(fm(one).squelch, Squelch::Percent(0));
    assert!(matches!(fm(one).rx_tone, Some(Tone::Dcs(_))));
    assert_eq!(extra(&one.extras, "vox"), Some("off"));
    assert_eq!(channel(&cp, "Two").tx_timeout, Timeout::Off);
}

#[test]
fn a_missing_transmit_frequency_is_only_ok_for_receive_only_channels() {
    let channels = "channels:\n  - am:\n      id: ch1\n      name: Tower\n      rxFrequency: 118.805 MHz\n      \
        txFrequency: ~\n      rxOnly: RXONLY\n";
    let (cp, diags) = parse_text(&channels.replace("RXONLY", "true"));
    assert_eq!(diags.count(Severity::Warning), 0, "{diags:?}");
    let tower = channel(&cp, "Tower");
    assert!(tower.rx_only && tower.tx_frequency == tower.rx_frequency);
    // A channel that may transmit must not guess: it becomes receive only, with a diagnostic.
    let (cp, diags) = parse_text(&channels.replace("RXONLY", "false"));
    assert!(channel(&cp, "Tower").rx_only);
    assert_eq!(by_code(&diags, Code::InvalidValue).len(), 1);
}

// --- writing ---------------------------------------------------------------------------------

#[test]
fn writes_the_qdmr_015_layout_without_the_editor_extras() {
    let mut c = fm_channel("a", "Rep", "146.94");
    c.scan.scan_list = Some(Id::new("s"));
    let mut cp = codeplug_with(vec![c, dmr_channel("b", "Dmr", "439.5625")]);
    cp.scan_lists.push(ScanList {
        id: Id::new("s"),
        name: "Scan".into(),
        channels: vec![Id::new("a")],
        provenance: None,
        extras: Extras::new(),
    });
    let (text, diags) = generate_text(&cp);
    assert!(
        text.starts_with("---\nversion: 0.15.1\n") && text.ends_with("...\n"),
        "{text}"
    );
    assert!(
        text.contains("  - fm:\n") && text.contains("  - dmr:\n"),
        "{text}"
    );
    assert!(text.contains("scanListRef: scan1"), "{text}");
    assert!(text.contains("scanLists:\n"), "{text}");
    // The OpenGD77 extension block is only written when it has something in it.
    assert!(!text.contains("openGD77"), "{text}");
    assert!(diags.is_empty(), "{diags:?}");
}

#[test]
fn tx_admit_and_scan_lists_are_written_without_warnings() {
    for permit in [
        TxPermit::Always,
        TxPermit::ChannelFree,
        TxPermit::DifferentTone,
    ] {
        let mut c = fm_channel("a", "A", "146.52");
        c.tx_permit = permit;
        let (text, diags) = one_channel(c);
        let word = match permit {
            TxPermit::Always => "Always",
            TxPermit::ChannelFree => "Free",
            _ => "Tone",
        };
        assert!(text.contains(&format!("admit: {word}")), "{text}");
        assert!(diags.is_empty(), "{diags:?}");
    }
    let mut c = dmr_channel("d", "D", "439.5625");
    c.tx_permit = TxPermit::SameColorCode;
    let (text, diags) = one_channel(c);
    assert!(
        text.contains("admit: ColorCode") && diags.is_empty(),
        "{text}{diags:?}"
    );
}

#[test]
fn nothing_is_limited_truncated_or_dropped() {
    let long = "N".repeat(40);
    let mut cp = Codeplug::default();
    for i in 0..2000 {
        let mut c = if i % 2 == 0 {
            fm_channel(&format!("c{i}"), &format!("{long}{i}"), "146.52")
        } else {
            dmr_channel(&format!("c{i}"), &format!("{long}{i}"), "439.5625")
        };
        c.tx_timeout = Timeout::Seconds(1 + i);
        cp.channels.push(c);
    }
    for i in 0..100 {
        cp.talkgroups
            .push(talkgroup(&format!("t{i}"), &format!("{long}{i}"), i + 1));
    }
    cp.talkgroup_lists.push(TalkgroupList {
        id: Id::new("l"),
        name: long.clone(),
        talkgroups: (0..100).map(|i| Id::new(format!("t{i}"))).collect(),
        provenance: None,
        extras: Extras::new(),
    });
    for z in 0..100 {
        cp.zones.push(Zone {
            id: Id::new(format!("z{z}")),
            name: format!("{long}{z}"),
            channels: (0..100)
                .map(|i| Id::new(format!("c{}", z * 10 + i)))
                .collect(),
            provenance: None,
            extras: Extras::new(),
        });
    }
    cp.radio_ids.push(RadioId {
        id: Id::new("r"),
        name: long.clone(),
        number: DmrNumber::new(1234567).unwrap(),
        provenance: None,
        extras: Extras::new(),
    });
    let (text, diags) = generate_text(&cp);
    assert!(
        diags.is_empty(),
        "{:?}",
        diags.iter().take(3).collect::<Vec<_>>()
    );
    let (back, _) = parse_text(&text);
    assert_eq!(back.channels.len(), 2000);
    assert_eq!(back.talkgroups.len(), 100);
    assert_eq!(back.talkgroup_lists[0].talkgroups.len(), 100);
    assert_eq!(back.zones.len(), 100);
    assert!(back.zones.iter().all(|z| z.channels.len() == 100));
    assert_eq!(back.radio_ids[0].name, long);
    assert_eq!(back.channels[1999].name, format!("{long}1999"));
    // The timeouts are not stepped either.
    assert_eq!(back.channels[1].tx_timeout, Timeout::Seconds(2));
}

#[test]
fn control_characters_in_names_are_still_replaced_and_reported() {
    let (text, diags) = one_channel(fm_channel("a", "Two\nlines", "146.52"));
    assert!(text.contains("name: Two lines"), "{text}");
    assert_eq!(by_code(&diags, Code::NameRenamed).len(), 1);
}

#[test]
fn am_channels_round_trip() {
    let mut tower = am_channel("a", "Tower", "118.805");
    tower.rx_only = true;
    let mut ground = am_channel("b", "Ground", "121.9");
    ground.mode = Mode::Am(AmSettings {
        squelch: Squelch::Percent(30),
    });
    ground.tx_timeout = Timeout::Seconds(60);
    let (text, diags) = generate_text(&codeplug_with(vec![tower, ground]));
    assert!(diags.is_empty(), "{diags:?}");
    assert!(text.contains("  - am:\n"), "{text}");
    // Like qdmr's own example, a receive-only channel has no transmit frequency.
    assert!(
        text.contains("txFrequency: ~") && text.contains("txFrequency: 121.9 MHz"),
        "{text}"
    );
    assert!(
        !text.contains("bandwidth") && !text.contains("admit"),
        "{text}"
    );
    let (back, diags) = parse_text(&text);
    assert_eq!(diags.count(Severity::Warning), 0, "{diags:?}");
    let tower = channel(&back, "Tower");
    assert!(tower.rx_only && tower.tx_frequency == mhz("118.805"));
    assert_eq!(
        tower.mode,
        Mode::Am(AmSettings {
            squelch: Squelch::Default
        })
    );
    let ground = channel(&back, "Ground");
    assert_eq!(
        ground.mode,
        Mode::Am(AmSettings {
            squelch: Squelch::Percent(30)
        })
    );
    assert_eq!(ground.tx_timeout, Timeout::Seconds(60));
    let (again, _) = generate_text(&back);
    assert_eq!(text, again);
    // The RadioFoundry editor has no AM: the driver leaves the channels out and says so.
    let (rf, diags) = generate_with(radiofoundry(), &back);
    assert!(!rf.contains("118.805"));
    assert_eq!(by_code(&diags, Code::ItemDropped).len(), 2);
}

#[test]
fn an_am_channel_that_restricts_transmitting_keeps_the_restriction() {
    let mut c = am_channel("a", "Busy", "121.9");
    c.tx_permit = TxPermit::ChannelFree;
    let (text, _) = one_channel(c);
    assert!(text.contains("admit: Free"), "{text}");
}

#[test]
fn timeouts_are_plain_seconds_and_zero_is_off() {
    for (timeout, written) in [
        (Timeout::Default, "timeout: !default \"\""),
        (Timeout::Off, "timeout: 0\n"),
        (Timeout::Seconds(0), "timeout: 0\n"),
        (Timeout::Seconds(1), "timeout: 1\n"),
        (Timeout::Seconds(100), "timeout: 100\n"),
        (Timeout::Seconds(3600), "timeout: 3600\n"),
    ] {
        let mut c = fm_channel("a", "A", "146.52");
        c.tx_timeout = timeout;
        let (text, diags) = one_channel(c);
        assert!(text.contains(written), "{timeout:?}\n{text}");
        assert!(diags.is_empty(), "{timeout:?}: {diags:?}");
        let (back, _) = parse_text(&text);
        let expected = if timeout == Timeout::Seconds(0) {
            Timeout::Off
        } else {
            timeout
        };
        assert_eq!(back.channels[0].tx_timeout, expected, "{timeout:?}");
    }
}

#[test]
fn squelch_zero_is_open_and_other_values_round_to_a_level() {
    let written = |squelch: Squelch| {
        let mut c = fm_channel("a", "A", "146.52");
        c.mode = Mode::Fm(FmSettings {
            squelch,
            ..fm(&c).clone()
        });
        one_channel(c)
    };
    let (text, diags) = written(Squelch::Percent(0));
    assert!(
        text.contains("squelch: 0\n") && diags.is_empty(),
        "{text}{diags:?}"
    );
    let (text, diags) = written(Squelch::Percent(50));
    assert!(
        text.contains("squelch: 5\n") && diags.is_empty(),
        "{text}{diags:?}"
    );
    let (text, diags) = written(Squelch::Percent(100));
    assert!(
        text.contains("squelch: 10\n") && diags.is_empty(),
        "{text}{diags:?}"
    );
    let (text, diags) = written(Squelch::Default);
    assert!(text.contains("squelch: !default"), "{text}");
    assert!(diags.is_empty());
    // 44 % is between levels 4 and 5: the nearest is used and the change reported.
    let (text, diags) = written(Squelch::Percent(44));
    assert!(text.contains("squelch: 4\n"), "{text}");
    assert_eq!(by_code(&diags, Code::ValueChanged).len(), 1);
    // The same codeplug through the editor, which reads 0 as "default", is reported.
    let mut c = fm_channel("a", "A", "146.52");
    c.mode = Mode::Fm(FmSettings {
        squelch: Squelch::Percent(0),
        ..fm(&c).clone()
    });
    let (_, diags) = generate_with(radiofoundry(), &codeplug_with(vec![c]));
    assert_eq!(by_code(&diags, Code::ValueChanged).len(), 1);
}

#[test]
fn power_levels_are_kept_and_watts_are_rounded_down_with_a_warning() {
    let mut c = fm_channel("a", "A", "146.52");
    c.power = Power::Milliwatts(4000);
    let (text, diags) = one_channel(c);
    assert!(text.contains("power: Mid"), "{text}");
    assert_eq!(by_code(&diags, Code::ValueChanged).len(), 1);
    let (cp, _) = parse_text(
        "channels:\n  - fm:\n      name: X\n      rxFrequency: 146.52\n      power: Max\n",
    );
    assert_eq!(extra(&cp.channels[0].extras, "power"), Some("Max"));
    assert!(generate_text(&cp).0.contains("power: Max"));
}

// --- round trips -----------------------------------------------------------------------------

#[test]
fn parse_generate_parse_gives_the_same_codeplug_and_the_same_bytes() {
    for path in QDMR_FILES.into_iter().chain(RF_FILES) {
        let (first, _) = parse_ok(&fixture(path));
        let (text, diags) = generate_text(&first);
        assert_eq!(diags.count(Severity::Warning), 0, "{path}: {diags:?}");
        let (second, _) = parse_text(&text);
        // Nothing is cut, stepped or dropped, so the model is equal apart from where it was read.
        let strip = |cp: &Codeplug| {
            let mut value = serde_json::to_value(cp).unwrap();
            fn walk(v: &mut serde_json::Value) {
                match v {
                    serde_json::Value::Object(map) => {
                        map.remove("provenance");
                        map.values_mut().for_each(walk);
                    }
                    serde_json::Value::Array(items) => items.iter_mut().for_each(walk),
                    _ => {}
                }
            }
            walk(&mut value);
            if let Some(own) = value["extras"]["qdmr"].as_object_mut() {
                own.remove("version");
            }
            value
        };
        assert_eq!(strip(&first), strip(&second), "{path}\n{text}");
        let (again, _) = generate_text(&second);
        assert_eq!(text, again, "{path}");
    }
}

#[test]
fn kept_sections_and_settings_come_back() {
    let (cp, _) = parse_ok(&fixture("qdmr/enumerate.yaml"));
    let (text, _) = generate_text(&cp);
    assert!(
        text.contains("positioning:") && text.contains("APRS APAT81"),
        "{text}"
    );
    assert!(
        text.contains("micLevel: 3") && text.contains("tot: 60"),
        "{text}"
    );
    assert!(text.contains("roaming:"), "{text}");
}

// --- the two drivers together ----------------------------------------------------------------

#[test]
fn extras_never_cross_between_the_two_drivers() {
    let (cp, _) = parse_ok(&fixture("qdmr/enumerate.yaml"));
    assert!(cp.extras.contains_key("qdmr") && !cp.extras.contains_key("radiofoundry"));
    let (text, _) = generate_with(radiofoundry(), &cp);
    assert!(
        !text.contains("positioning:") && !text.contains("tot: 60"),
        "{text}"
    );
}

#[test]
fn qdmr_to_radiofoundry_keeps_the_channels_and_reports_what_the_editor_cannot_hold() {
    let (cp, _) = parse_ok(&fixture("qdmr/enumerate.yaml"));
    let (text, diags) = generate_with(radiofoundry(), &cp);
    let (back, _) = {
        let (result, diags) = parse_with(radiofoundry(), &files_with("codeplug.yaml", &text));
        (result.unwrap(), diags)
    };
    assert_eq!(back.channels.len(), cp.channels.len());
    assert!(!by_code(&diags, Code::NameTruncated).is_empty());
    // Off becomes the default, 0 squelch becomes level 1, and the scan lists and admit settings
    // are written but ignored by the editor.
    let changed = by_code(&diags, Code::ValueChanged);
    for field in ["tx_timeout", "squelch"] {
        assert!(
            changed
                .iter()
                .any(|d| d.location.field.as_deref() == Some(field)),
            "{field}"
        );
    }
    assert!(
        by_code(&diags, Code::DataNotWritten)
            .iter()
            .any(|d| d.message.contains("scan list"))
    );
    assert!(changed.iter().any(|d| d.message.contains("TX admit")));
}

#[test]
fn radiofoundry_to_qdmr_keeps_the_channels_and_drops_the_editor_block() {
    for path in RF_FILES {
        let (result, _) = parse_with(radiofoundry(), &fixture(path));
        let cp = result.unwrap();
        let (text, diags) = generate_text(&cp);
        assert_eq!(diags.count(Severity::Warning), 0, "{path}: {diags:?}");
        assert!(!text.contains("radioFoundry"), "{path}");
        let (back, _) = parse_text(&text);
        assert_eq!(back.channels.len(), cp.channels.len(), "{path}");
        assert_eq!(back.talkgroups.len(), cp.talkgroups.len(), "{path}");
        assert!(
            back.channels
                .iter()
                .zip(&cp.channels)
                .all(|(a, b)| a.rx_only == b.rx_only)
        );
    }
}

#[test]
fn a_codeplug_from_another_format_round_trips() {
    // An OpenGD77-style codeplug: a scan list, a zone, a talkgroup list.
    let mut a = fm_channel("a", "Simplex", "146.52");
    a.scan.scan_list = Some(Id::new("s"));
    a.tx_permit = TxPermit::ChannelFree;
    let b = dmr_channel("b", "DMR", "439.5625");
    let mut cp = codeplug_with(vec![a, b]);
    cp.scan_lists.push(ScanList {
        id: Id::new("s"),
        name: "Scan".into(),
        channels: vec![Id::new("a"), Id::new("b")],
        provenance: None,
        extras: Extras::new(),
    });
    cp.zones.push(Zone {
        id: Id::new("z"),
        name: "Zone".into(),
        channels: vec![Id::new("a"), Id::new("b")],
        provenance: None,
        extras: Extras::new(),
    });
    let (text, diags) = generate_text(&cp);
    assert!(diags.is_empty(), "{diags:?}");
    let (back, _) = parse_text(&text);
    assert_eq!(back.channels.len(), 2);
    assert_eq!(channel(&back, "Simplex").tx_permit, TxPermit::ChannelFree);
    assert!(channel(&back, "Simplex").scan.scan_list.is_some());
    assert_eq!(back.scan_lists[0].channels.len(), 2);
    assert_eq!(back.zones[0].channels.len(), 2);
}

// --- bad input -------------------------------------------------------------------------------

#[test]
fn input_that_is_not_a_qdmr_file_is_fatal_not_a_panic() {
    for (name, bytes) in [
        ("codeplug.yaml", b"name: nothing\n".to_vec()),
        ("codeplug.yaml", b"- a\n- b\n".to_vec()),
        ("codeplug.yaml", b"channels: [".to_vec()),
        ("codeplug.yaml", vec![0xff, 0xfe, 0, 1, 2, 3]),
        ("codeplug.yaml", Vec::new()),
        ("notes.txt", b"hello".to_vec()),
    ] {
        let mut files = FileSet::new();
        files.put(name, bytes);
        let (result, _) = parse_with(driver(), &files);
        assert!(result.is_err());
    }
    assert!(parse_with(driver(), &FileSet::new()).0.is_err());
}

#[test]
fn corrupted_and_truncated_files_never_panic() {
    for path in QDMR_FILES.into_iter().chain(RF_FILES) {
        let text = fixture_text(path);
        let mut cuts: Vec<usize> = (0..text.len()).step_by(97).collect();
        cuts.push(text.len());
        for cut in cuts {
            if let Some(head) = text.get(..cut) {
                let _ = parse_with(driver(), &files_with("codeplug.yaml", head));
            }
        }
        // Swap structure characters for junk.
        for (from, to) in [(':', ";"), ('[', "{"), ('-', "~"), ('\n', "\n\t")] {
            let broken = text.replace(from, to);
            let _ = parse_with(driver(), &files_with("codeplug.yaml", &broken));
        }
    }
}
