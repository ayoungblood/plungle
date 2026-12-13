//! Tests of the Anytone CPS driver (`anytone_x78`) against the real exports in
//! `fixtures/anytone_d878uv/` and against hand-made broken input.
//!
//! Differences from the legacy driver (checked 2026-12-12 with `legacy/target/debug/plungle`,
//! `parse` then `generate`; the new model's channels, zones, scan lists, talkgroups and lists
//! match legacy's field for field on both fixtures):
//!
//! * Legacy writes only six files, no `.LST`, no `Zone`-independent files (APRS, HotKey,
//!   OptionalSetting, ...); the new driver keeps every other file verbatim and writes the `.LST`.
//! * Legacy drops the VFO A/B rows (channels 4001, 4002); the new driver keeps them.
//! * Legacy sets a zone's A/B channels to its first two members; the new one keeps the CPS's.
//! * Legacy hard-codes the 878 column set, defaults and `Custom CTCSS` of 251.1, writes
//!   `TalkGroups.CSV`, and derives scan lists from zones; on the D578UV sample (`rmham`) its
//!   output differs from the export on most channel rows. The new driver reproduces the export.
//! * Legacy panics on unknown power, tone or type values; the new one reports diagnostics.

// Integration tests are outside `cfg(test)`, so clippy.toml's allowances do not apply.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use plungle_core::diagnostics::{Code, Diagnostic, Diagnostics, Fatal, Severity};
use plungle_core::drivers::{self, Detection, Driver, GenerateOptions, ParseOptions};
use plungle_core::json;
use plungle_core::model::{
    CallType, Channel, ChannelScan, Codeplug, DmrSettings, Extras, FmSettings, Id, Mode, Talkgroup,
    TxPermit,
};
use plungle_core::package::FileSet;
use plungle_core::values::{
    ColorCode, CtcssTone, DcsCode, DcsPolarity, DmrNumber, Frequency, Power, Squelch, Timeout,
    Timeslot, Tone,
};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures");
const BASIC: &str = "anytone_d878uv/basic";
const RMHAM: &str = "anytone_d878uv/rmham_anytone_2024-11-27/Export";

// --- helpers ---------------------------------------------------------------------------------

fn driver() -> &'static dyn Driver {
    drivers::find("anytone_x78").expect("driver is registered")
}

/// The CSV and LST files of a fixture folder (the .rdt/.dcf files are binary codeplugs).
fn load(dir: &str) -> FileSet {
    let root = format!("{FIXTURES}/{dir}");
    let mut files = FileSet::new();
    for entry in std::fs::read_dir(root).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().to_string();
        let upper = name.to_uppercase();
        if upper.ends_with(".CSV") || upper.ends_with(".LST") {
            files.put(&name, std::fs::read(entry.path()).unwrap());
        }
    }
    files
}

fn basic() -> FileSet {
    load(BASIC)
}

fn text_of(files: &FileSet, name: &str) -> String {
    String::from_utf8(files.get(name).expect("file exists").bytes.clone()).unwrap()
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

fn generate(codeplug: &Codeplug) -> (FileSet, Diagnostics) {
    let mut diags = Diagnostics::new();
    let files = driver()
        .generate(codeplug, &GenerateOptions::default(), &mut diags)
        .expect("generate succeeds");
    (files, diags)
}

fn file_text(files: &FileSet, name: &str) -> String {
    String::from_utf8_lossy(&files.get(name).expect("file was written").bytes).into_owned()
}

fn without_cr(text: &str) -> String {
    text.replace('\r', "")
}

fn by_code(diags: &Diagnostics, code: Code) -> Vec<&Diagnostic> {
    diags.iter().filter(|d| d.code == code).collect()
}

fn problems(diags: &Diagnostics) -> usize {
    diags.count(Severity::Error) + diags.count(Severity::Warning)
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

fn codeplug_with(channels: Vec<Channel>) -> Codeplug {
    Codeplug {
        channels,
        ..Codeplug::default()
    }
}

/// `Channel.CSV` data row `n` (1-based) of the fixture, as text.
fn fixture_row(files: &FileSet, name: &str, n: usize) -> String {
    text_of(files, name).lines().nth(n).unwrap().to_string()
}

// --- registration and detection --------------------------------------------------------------

#[test]
fn driver_is_registered_with_declared_limits() {
    let info = driver().info();
    assert_eq!(info.id, "anytone_x78");
    assert!(info.can_parse && info.can_generate);
    assert_eq!(info.limits.channels, Some(4000));
    assert_eq!(info.limits.channel_name_len, Some(16));
    assert_eq!(info.limits.zones, Some(250));
    assert_eq!(info.limits.channels_per_zone, Some(250));
    assert_eq!(info.limits.talkgroups, Some(10_000));
    assert!(!info.limits.frequency_ranges.is_empty());
    assert!(info.radios.iter().any(|r| r.contains("D878UV")));
    assert!(!info.export_instructions.is_empty() && !info.import_instructions.is_empty());
}

#[test]
fn detects_its_exports_and_does_not_claim_other_formats() {
    assert_eq!(driver().detect(&basic()), Detection::Certain);
    assert_eq!(driver().detect(&load(RMHAM)), Detection::Certain);

    let opengd77 = drivers::find("opengd77_rt3s").unwrap();
    assert_eq!(opengd77.detect(&basic()), Detection::No);
    assert_eq!(opengd77.detect(&load(RMHAM)), Detection::No);

    // The other formats' fixtures are not claimed.
    for (dir, id) in [
        ("opengd77_rt3s/basic", "opengd77_rt3s"),
        ("chirp_generic", "chirp_generic"),
    ] {
        let mut files = FileSet::new();
        let root = format!("{FIXTURES}/{dir}");
        for entry in std::fs::read_dir(root).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_file() {
                let name = entry.file_name().to_string_lossy().to_string();
                files.put(&name, std::fs::read(entry.path()).unwrap());
            }
        }
        assert_eq!(driver().detect(&files), Detection::No, "{id}");
    }

    // The Alinco CPS has the same columns but "TX Prohibit": possible, not certain.
    let alinco = text_of(&basic(), "Channel.CSV").replace("PTT Prohibit", "TX Prohibit");
    let mut files = FileSet::new();
    files.put("Channel.CSV", alinco.into_bytes());
    assert_eq!(driver().detect(&files), Detection::Possible);

    let mut names_only = FileSet::new();
    for name in ["Channel.CSV", "Zone.CSV", "ScanList.CSV"] {
        names_only.put(name, b"x\n".to_vec());
    }
    assert_eq!(driver().detect(&names_only), Detection::Likely);
    let mut other = FileSet::new();
    other.put("Channels.csv", b"Channel Number,Channel Name\n".to_vec());
    assert_eq!(driver().detect(&other), Detection::No);
    assert_eq!(driver().detect(&FileSet::new()), Detection::No);
}

// --- parsing the basic fixture (AT-D878UV CPS 3.04) --------------------------------------------

#[test]
fn parses_basic_counts_and_references() {
    let (codeplug, diags) = parse_ok(&basic());
    assert_eq!(codeplug.source.as_deref(), Some("anytone_x78"));
    // 21 rows, minus the VFO A/B rows (4001, 4002).
    assert_eq!(codeplug.channels.len(), 19);
    assert_eq!(codeplug.zones.len(), 3);
    assert_eq!(codeplug.scan_lists.len(), 3);
    assert_eq!(codeplug.talkgroups.len(), 10);
    assert_eq!(codeplug.talkgroup_lists.len(), 2);
    assert_eq!(codeplug.radio_ids.len(), 2);
    assert_eq!(problems(&diags), 0, "{diags:?}");
    assert!(diags.iter().all(|d| d.code == Code::EncodingDetected));

    let zone = &codeplug.zones[0];
    assert_eq!(zone.name, "VHF");
    let members: Vec<&str> = zone
        .channels
        .iter()
        .map(|id| codeplug.channel(id).unwrap().name.as_str())
        .collect();
    assert_eq!(
        members,
        [
            "VHF Low CTCSS",
            "VHF Mid DCS",
            "VHF High Cross",
            "VHF Turbo Cross",
            "VHF CTCSS C260",
            "VHF Dig Rep C1S1"
        ]
    );
    // The zone's A and B channels are the 2nd and 1st member, not the usual first two.
    let own = &zone.extras["anytone_x78"];
    assert_eq!(own["A Channel"], "vhf-mid-dcs");
    assert_eq!(own["B Channel"], "vhf-low-ctcss");
    assert!(codeplug.zones[1].extras.is_empty());

    let list = &codeplug.talkgroup_lists[0];
    assert_eq!(list.name, "Brandmeister");
    let names: Vec<&str> = list
        .talkgroups
        .iter()
        .map(|id| codeplug.talkgroup(id).unwrap().name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "BM Alabama",
            "BM Alaska",
            "BM Arizona",
            "BM Colorado",
            "BM KC Wide"
        ]
    );
    assert_eq!(codeplug.scan_lists[0].name, "VHF");
    assert_eq!(codeplug.scan_lists[0].channels.len(), 6);
    assert_eq!(codeplug.radio_ids[0].name, "ID12345678");
    assert_eq!(codeplug.radio_ids[0].number.value(), 12_345_678);
    assert_eq!(codeplug.radio_ids[1].number.value(), 9876);
}

#[test]
fn parses_basic_talkgroups() {
    let (codeplug, _) = parse_ok(&basic());
    let find = |name: &str| codeplug.talkgroups.iter().find(|t| t.name == name).unwrap();
    assert_eq!(find("All Call").number, DmrNumber::ALL_CALL);
    assert_eq!(find("All Call").call_type, CallType::AllCall);
    assert_eq!(find("Private Call 909").call_type, CallType::Private);
    assert_eq!(find("BM Alabama").number.value(), 3101);
    assert!(!find("BM Alabama").alert);
    assert!(find("BM KC Wide").alert, "Online Alert");
    assert!(find("BM KC Wide").extras.is_empty());
    let provenance = find("BM Alabama").provenance.as_ref().unwrap();
    assert_eq!(provenance.driver, "anytone_x78");
    assert_eq!(
        (provenance.file.as_str(), provenance.line),
        ("TalkGroups.CSV", 7)
    );
}

#[test]
fn parses_basic_analog_channels_field_by_field() {
    let (codeplug, _) = parse_ok(&basic());

    let simplex = channel(&codeplug, "VHF Simplex");
    assert_eq!(simplex.id.as_str(), "vhf-simplex");
    assert_eq!(simplex.rx_frequency, mhz("146.52"));
    assert_eq!(simplex.power, Power::watts(5), "High");
    assert_eq!(fm(simplex).bandwidth, FmSettings::WIDE);
    assert_eq!(fm(simplex).rx_tone, None);
    assert_eq!(simplex.tx_permit, TxPermit::Always, "Off");
    assert_eq!(simplex.tx_timeout, Timeout::Default);
    assert!(simplex.scan.scan_list.is_some(), "scan list Simplex");
    assert!(simplex.extras.is_empty(), "defaults are not stored");
    let provenance = simplex.provenance.as_ref().unwrap();
    assert_eq!(
        (provenance.file.as_str(), provenance.line),
        ("Channel.CSV", 2)
    );

    // 62.5 Hz is in the CPS list; 67.0 for TX.
    let low = channel(&codeplug, "VHF Low CTCSS");
    assert_eq!(low.power, Power::watts(1), "Low");
    assert_eq!(low.rx_frequency, mhz("145.115"));
    assert_eq!(low.tx_frequency, mhz("144.515"));
    assert_eq!(fm(low).rx_tone, ctcss("62.5"));
    assert_eq!(fm(low).tx_tone, ctcss("67.0"));

    // DCS in both directions, including the unusual D000I.
    let mid = channel(&codeplug, "VHF Mid DCS");
    assert_eq!(mid.power, Power::Milliwatts(2500), "Mid");
    assert_eq!(fm(mid).rx_tone, dcs("D021N"));
    assert_eq!(fm(mid).tx_tone, dcs("D000I"));
    let Some(Tone::Dcs(code)) = fm(mid).tx_tone else {
        panic!("not DCS")
    };
    assert_eq!(code.polarity(), DcsPolarity::Inverted);

    // Mixed kinds and a custom CTCSS tone.
    assert_eq!(
        fm(channel(&codeplug, "VHF High Cross")).rx_tone,
        ctcss("254.1")
    );
    assert_eq!(
        fm(channel(&codeplug, "VHF High Cross")).tx_tone,
        dcs("D777N")
    );
    assert_eq!(
        fm(channel(&codeplug, "VHF Turbo Cross")).rx_tone,
        dcs("D777I")
    );
    let custom = channel(&codeplug, "VHF CTCSS C260");
    assert_eq!(fm(custom).rx_tone, ctcss("260.0"));
    assert_eq!(custom.extras["anytone_x78"]["Custom CTCSS"], "260.0");

    // Busy lock spellings, narrow bandwidth, receive only.
    assert_eq!(
        channel(&codeplug, "UHF BCL CD").tx_permit,
        TxPermit::DifferentTone
    );
    let cfree = channel(&codeplug, "UHF BCL CFree");
    assert_eq!(cfree.tx_permit, TxPermit::ChannelFree);
    assert_eq!(fm(cfree).bandwidth, FmSettings::NARROW);
    assert!(channel(&codeplug, "UHF RX Only").rx_only);
    // Channel numbers are slots: a gap is kept on the channel after it.
    assert_eq!(
        channel(&codeplug, "UHF RX Only").extras["anytone_x78"]["No."],
        "22"
    );
    assert_eq!(channel(&codeplug, "GMRS 22/R").tx_frequency, mhz("467.725"));
}

#[test]
fn parses_basic_digital_channels_field_by_field() {
    let (codeplug, _) = parse_ok(&basic());
    let tg = |name: &str| {
        codeplug
            .talkgroups
            .iter()
            .find(|t| t.name == name)
            .unwrap()
            .id
            .clone()
    };
    let radio = |name: &str| {
        codeplug
            .radio_ids
            .iter()
            .find(|r| r.name == name)
            .unwrap()
            .id
            .clone()
    };

    let rep = channel(&codeplug, "VHF Dig Rep C1S1");
    assert_eq!(dmr(rep).color_code, ColorCode::new(1).unwrap());
    assert_eq!(dmr(rep).timeslot, Timeslot::One);
    assert_eq!(dmr(rep).talkgroup, Some(tg("Contact 1")));
    assert_eq!(dmr(rep).talkgroup_list, None);
    assert_eq!(dmr(rep).radio_id, Some(radio("ID12345678")));
    assert_eq!(rep.tx_permit, TxPermit::Always);

    let c7 = channel(&codeplug, "UHF Dig Rep C7S2");
    assert_eq!(dmr(c7).color_code.value(), 7);
    assert_eq!(dmr(c7).timeslot, Timeslot::Two);
    assert_eq!(c7.tx_permit, TxPermit::ChannelFree, "ChannelFree");
    assert_eq!(c7.power, Power::Milliwatts(2500));
    assert_eq!(dmr(c7).talkgroup, Some(tg("2 CONTACT")));

    assert_eq!(
        dmr(channel(&codeplug, "UHF Dig AllCall")).talkgroup,
        Some(tg("All Call"))
    );
    assert_eq!(
        dmr(channel(&codeplug, "UHF Dig PriCall")).talkgroup,
        Some(tg("Private Call 909"))
    );
    let bm = channel(&codeplug, "UHF Dig BM");
    assert_eq!(bm.tx_permit, TxPermit::SameColorCode);
    assert_eq!(dmr(bm).color_code.value(), 15);
    assert!(dmr(bm).talkgroup_list.is_some());
    let alt = channel(&codeplug, "UHF Dig Alt ID");
    assert_eq!(dmr(alt).radio_id, Some(radio("ID9876")));
    assert_eq!(alt.tx_permit, TxPermit::DifferentColorCode);
    assert!(alt.rx_only, "PTT Prohibit On");
    // Only the channel number (a gap precedes it) is stored, no CPS-default columns.
    assert_eq!(rep.extras["anytone_x78"].len(), 1, "{:?}", rep.extras);
    assert!(channel(&codeplug, "UHF Dig BM").extras.is_empty());
}

// --- parsing the RMHAM sample (D578UV CPS layout) ----------------------------------------------

#[test]
fn parses_the_rmham_export() {
    let (codeplug, diags) = parse_ok(&load(RMHAM));
    assert_eq!(codeplug.channels.len(), 255, "257 rows minus VFO A/B");
    assert_eq!(codeplug.zones.len(), 18);
    assert_eq!(codeplug.scan_lists.len(), 9);
    assert_eq!(codeplug.talkgroups.len(), 31, "from ContactTalkGroups.CSV");
    assert_eq!(codeplug.talkgroup_lists.len(), 18);
    assert_eq!(codeplug.radio_ids.len(), 1);
    assert_eq!(problems(&diags), 0, "{diags:?}");

    let own = &codeplug.extras["anytone_x78"];
    assert_eq!(own["talkgroups file"], "ContactTalkGroups.CSV");
    assert!(own["list file"].ends_with(".LST"));
    assert_eq!(own["vfo rows"].lines().count(), 2);
    assert!(
        own.contains_key("AMAir.CSV"),
        "a file with a NUL byte is kept"
    );
    // Headers that differ from the 878's are kept: the duplicate "Name" column, the blank
    // "B Channel" header and the newer channel columns.
    for key in [
        "Channel.CSV header",
        "Zone.CSV header",
        "RadioIDList.CSV header",
    ] {
        assert!(own.contains_key(key), "{key}");
    }
    assert!(own["RadioIDList.CSV header"].ends_with(",\"Name\",\"Name\""));

    let abq = channel(&codeplug, "ABQ Local");
    assert_eq!(dmr(abq).color_code.value(), 7);
    assert_eq!(dmr(abq).timeslot, Timeslot::Two);
    assert_eq!(abq.rx_frequency, mhz("442.9"));
    assert_eq!(abq.tx_frequency, mhz("447.9"));
    assert_eq!(abq.tx_permit, TxPermit::DifferentColorCode);
    assert!(
        abq.extras.is_empty(),
        "newer-layout defaults are not stored"
    );
    // A channel at 224.74 MHz (1.25 m) is read and kept.
    let guy = channel(&codeplug, "Guy 220");
    assert_eq!(guy.rx_frequency, mhz("224.74"));
    assert_eq!(fm(guy).bandwidth, FmSettings::NARROW);
    assert_eq!(fm(guy).rx_tone, ctcss("88.5"));
    // A zone's B channel may be a channel that is not a member of it.
    let zone = codeplug
        .zones
        .iter()
        .find(|z| z.name == "RMHAM South")
        .unwrap();
    assert_eq!(zone.extras["anytone_x78"]["B Channel"], "abq-local");
    assert!(zone.channels.iter().all(|id| id.as_str() != "abq-local"));
    // Frequencies of members disambiguate; names alone are unique here.
    assert_eq!(codeplug.scan_lists[0].channels.len(), 26);
}

// --- round trips -----------------------------------------------------------------------------

fn assert_round_trip(dir: &str) {
    let original = load(dir);
    let (codeplug, _) = parse_ok(&original);
    let (files, diags) = generate(&codeplug);
    // The D578UV layout gets one warning about its power levels (see the dedicated test).
    assert_eq!(problems(&diags), usize::from(dir == RMHAM), "{diags:?}");
    assert_eq!(
        files.len(),
        original.len(),
        "same set of files, including the .LST"
    );
    for file in original.iter() {
        let generated = file_text(&files, &file.path);
        assert!(generated.contains("\r\n"), "{} should use CRLF", file.path);
        assert_eq!(
            without_cr(&generated),
            without_cr(&String::from_utf8_lossy(&file.bytes)),
            "{}",
            file.path
        );
    }
}

#[test]
fn same_driver_round_trip_reproduces_the_basic_export() {
    assert_round_trip(BASIC);
}

#[test]
fn same_driver_round_trip_reproduces_the_rmham_export() {
    assert_round_trip(RMHAM);
}

#[test]
fn json_round_trip_generates_the_same_files() {
    for dir in [BASIC, RMHAM] {
        let (codeplug, _) = parse_ok(&load(dir));
        let bytes = json::write(&codeplug).unwrap();
        let mut diags = Diagnostics::new();
        let back = json::read("codeplug.json", &bytes, &mut diags).unwrap();
        assert_eq!(back, codeplug);
        let (direct, _) = generate(&codeplug);
        let (via_json, _) = generate(&back);
        for file in direct.iter() {
            assert_eq!(
                file_text(&direct, &file.path),
                file_text(&via_json, &file.path),
                "{}",
                file.path
            );
        }
    }
}

#[test]
fn index_file_lists_the_files_in_the_cps_order() {
    let (codeplug, _) = parse_ok(&basic());
    let (files, _) = generate(&codeplug);
    let list = without_cr(&file_text(&files, "basic.LST"));
    assert!(list.starts_with("25\n0,\"Channel.CSV\"\n1,\"RadioIDList.CSV\"\n"));
    assert!(list.ends_with("24,\"ARC4EncryptionCode.CSV\"\n"));

    // From another format there is no kept name or file: only the converted files.
    let (files, _) = generate(&codeplug_with(vec![fm_channel("a", "A", "146.52")]));
    assert_eq!(files.len(), 7);
    assert_eq!(
        without_cr(&file_text(&files, "plungle.LST")),
        "6\n0,\"Channel.CSV\"\n1,\"RadioIDList.CSV\"\n2,\"Zone.CSV\"\n3,\"ScanList.CSV\"\n4,\"TalkGroups.CSV\"\n5,\"ReceiveGroupCallList.CSV\"\n"
    );
}

// --- editing fixture rows --------------------------------------------------------------------

fn cells_of(line: &str) -> Vec<String> {
    line.trim_matches('"')
        .split("\",\"")
        .map(str::to_string)
        .collect()
}

fn quoted(cells: &[String]) -> String {
    format!("\"{}\"", cells.join("\",\""))
}

/// The basic fixture with `overrides` (column, value) applied to data row `row` (1-based) of
/// `Channel.CSV`.
fn basic_with_channel(row: usize, overrides: &[(&str, &str)]) -> FileSet {
    let mut files = basic();
    let text = text_of(&files, "Channel.CSV");
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let header = cells_of(&lines[0]);
    let mut cells = cells_of(&lines[row]);
    for (column, value) in overrides {
        let i = header.iter().position(|h| h == column).unwrap();
        cells[i] = value.to_string();
    }
    lines[row] = quoted(&cells);
    files.put("Channel.CSV", (lines.join("\n") + "\n").into_bytes());
    files
}

fn basic_replacing(file: &str, from: &str, to: &str) -> FileSet {
    let mut files = basic();
    let text = text_of(&files, file);
    assert!(text.contains(from), "{from} not in {file}");
    files.put(file, text.replacen(from, to, 1).into_bytes());
    files
}

// --- unmodeled data survives -----------------------------------------------------------------

#[test]
fn unmodeled_columns_survive_a_same_driver_round_trip() {
    // Row 1 is "VHF Simplex": switch on a few things plungle has no field for.
    let mut files = basic_with_channel(1, &[("Reverse", "On"), ("Work Alone", "On")]);
    // An unknown column after the standard ones.
    let text = text_of(&files, "Channel.CSV");
    let widened: Vec<String> = text
        .lines()
        .enumerate()
        .map(|(i, l)| {
            format!(
                "{l},\"{}\"",
                if i == 1 {
                    "custom value"
                } else if i == 0 {
                    "Future Column"
                } else {
                    ""
                }
            )
        })
        .collect();
    files.put("Channel.CSV", (widened.join("\n") + "\n").into_bytes());

    let (codeplug, diags) = parse_ok(&files);
    assert_eq!(by_code(&diags, Code::UnknownColumn).len(), 1);
    assert_eq!(problems(&diags), 0, "{diags:?}");
    let extras = &channel(&codeplug, "VHF Simplex").extras["anytone_x78"];
    assert_eq!(extras["Reverse"], "On");
    assert_eq!(extras["Work Alone"], "On");
    assert_eq!(extras["Future Column"], "custom value");
    assert!(!extras.contains_key("PTT ID"), "defaults are not stored");

    let (out, gen_diags) = generate(&codeplug);
    assert_eq!(problems(&gen_diags), 0, "{gen_diags:?}");
    assert_eq!(
        without_cr(&file_text(&out, "Channel.CSV")),
        text_of(&files, "Channel.CSV")
    );
}

#[test]
fn mixed_mode_channels_keep_their_transmit_mode_and_their_type() {
    let files = basic_with_channel(1, &[("Channel Type", "A+D TX A")]);
    let (codeplug, diags) = parse_ok(&files);
    let mixed = channel(&codeplug, "VHF Simplex");
    assert!(matches!(mixed.mode, Mode::Fm(_)));
    let unsupported = by_code(&diags, Code::UnsupportedFeature);
    assert_eq!(unsupported.len(), 1);
    assert_eq!(unsupported[0].severity, Severity::Warning);
    assert_eq!(
        unsupported[0].location.column.as_deref(),
        Some("Channel Type")
    );
    assert_eq!(mixed.extras["anytone_x78"]["Channel Type"], "A+D TX A");
    let (out, _) = generate(&codeplug);
    assert_eq!(
        fixture_row(&out, "Channel.CSV", 1).replace('\r', ""),
        fixture_row(&files, "Channel.CSV", 1)
    );

    let digital = basic_with_channel(1, &[("Channel Type", "D+A TX D")]);
    let (codeplug, _) = parse_ok(&digital);
    assert!(matches!(
        channel(&codeplug, "VHF Simplex").mode,
        Mode::Dmr(_)
    ));
}

#[test]
fn a_decode_tone_with_carrier_squelch_is_not_used() {
    let files = basic_with_channel(3, &[("Squelch Mode", "Carrier")]);
    let (codeplug, diags) = parse_ok(&files);
    assert_eq!(fm(channel(&codeplug, "VHF Low CTCSS")).rx_tone, None);
    assert_eq!(
        fm(channel(&codeplug, "VHF Low CTCSS")).tx_tone,
        ctcss("67.0")
    );
    let invalid = by_code(&diags, Code::InvalidValue);
    assert_eq!(invalid.len(), 1);
    assert_eq!(invalid[0].change.as_ref().unwrap().before, "62.5");
    // The same-driver output is what was read.
    let (out, _) = generate(&codeplug);
    assert_eq!(
        fixture_row(&out, "Channel.CSV", 3).replace('\r', ""),
        fixture_row(&files, "Channel.CSV", 3)
    );
}

#[test]
fn analog_contact_and_radio_id_cells_that_are_not_the_first_are_kept() {
    let files = basic_with_channel(
        1,
        &[
            ("Contact", "BM Alaska"),
            ("Contact TG/DMR ID", "3102"),
            ("Radio ID", "ID9876"),
        ],
    );
    let (codeplug, diags) = parse_ok(&files);
    assert_eq!(problems(&diags), 0, "{diags:?}");
    let extras = &channel(&codeplug, "VHF Simplex").extras["anytone_x78"];
    assert_eq!(extras["Contact"], "BM Alaska");
    assert_eq!(extras["Radio ID"], "ID9876");
    let (out, _) = generate(&codeplug);
    assert_eq!(
        fixture_row(&out, "Channel.CSV", 1).replace('\r', ""),
        fixture_row(&files, "Channel.CSV", 1)
    );
}

// --- problems in the input -------------------------------------------------------------------

#[test]
fn missing_channel_file_is_fatal_with_export_steps() {
    let mut files = FileSet::new();
    files.put("Zone.CSV", b"x\n".to_vec());
    let (result, _) = parse(&files);
    let Fatal(d) = result.unwrap_err();
    assert_eq!(d.code, Code::MissingFile);
    assert!(d.message.contains("Channel.CSV"));
    assert!(d.help.as_deref().unwrap().contains("Export All"));
}

#[test]
fn binary_channel_file_is_fatal() {
    let mut files = basic();
    files.put(
        "Channel.CSV",
        vec![0x00, 0x01, 0xFF, 0x00, 0x7F, 0x80, 0x00, 0x13],
    );
    let (result, _) = parse(&files);
    let Fatal(d) = result.unwrap_err();
    assert_eq!(d.code, Code::NotText);
}

#[test]
fn text_that_is_not_a_channel_list_reports_missing_columns() {
    let mut files = basic();
    files.put("Channel.CSV", b"this is not a codeplug\nat all\n".to_vec());
    let (codeplug, diags) = parse_ok(&files);
    assert!(codeplug.channels.is_empty());
    let missing = by_code(&diags, Code::MissingColumn);
    assert_eq!(missing.len(), 4, "name, type, rx, tx: {missing:?}");
    assert!(missing.iter().all(|d| d.severity == Severity::Error));
    assert!(!by_code(&diags, Code::UnresolvedReference).is_empty());
}

#[test]
fn missing_optional_files_are_reported_but_not_fatal() {
    let mut files = FileSet::new();
    files.put(
        "Channel.CSV",
        basic().get("Channel.CSV").unwrap().bytes.clone(),
    );
    let (codeplug, diags) = parse_ok(&files);
    assert_eq!(codeplug.channels.len(), 19);
    let missing = by_code(&diags, Code::MissingFile);
    assert_eq!(missing.len(), 5);
    let severity = |file: &str| {
        missing
            .iter()
            .find(|d| d.location.file.as_deref() == Some(file))
            .unwrap()
            .severity
    };
    assert_eq!(severity("TalkGroups.CSV"), Severity::Warning);
    assert_eq!(severity("Zone.CSV"), Severity::Warning);
    assert_eq!(severity("ScanList.CSV"), Severity::Info);
    assert_eq!(severity("RadioIDList.CSV"), Severity::Info);
    assert_eq!(severity("ReceiveGroupCallList.CSV"), Severity::Info);
    // The digital channels' contacts cannot be found.
    assert!(!by_code(&diags, Code::UnresolvedReference).is_empty());
}

#[test]
fn invalid_frequency_skips_the_row_with_line_and_column() {
    let mut files = basic_with_channel(1, &[("Receive Frequency", "146.5x000")]);
    let text = text_of(&files, "Channel.CSV");
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let header = cells_of(&lines[0]);
    let mut cells = cells_of(&lines[2]);
    cells[header
        .iter()
        .position(|h| h == "Transmit Frequency")
        .unwrap()] = "0.00000".into();
    lines[2] = quoted(&cells);
    files.put("Channel.CSV", (lines.join("\n") + "\n").into_bytes());
    let (codeplug, diags) = parse_ok(&files);
    assert_eq!(codeplug.channels.len(), 17);
    let skipped = by_code(&diags, Code::RecordSkipped);
    assert_eq!(skipped.len(), 2);
    assert_eq!(skipped[0].severity, Severity::Error);
    assert_eq!(skipped[0].location.file.as_deref(), Some("Channel.CSV"));
    assert_eq!(skipped[0].location.line, Some(2));
    assert_eq!(
        skipped[0].location.column.as_deref(),
        Some("Receive Frequency")
    );
    assert!(
        skipped[0].message.contains("146.5x000"),
        "{}",
        skipped[0].message
    );
    assert_eq!(
        skipped[1].location.column.as_deref(),
        Some("Transmit Frequency")
    );
    assert!(skipped[0].help.is_some());
}

#[test]
fn unknown_channel_type_skips_the_row() {
    let files = basic_with_channel(2, &[("Channel Type", "Q-Quantum")]);
    let (codeplug, diags) = parse_ok(&files);
    assert_eq!(codeplug.channels.len(), 18);
    let skipped = by_code(&diags, Code::RecordSkipped);
    assert_eq!(skipped.len(), 1);
    assert_eq!(skipped[0].location.column.as_deref(), Some("Channel Type"));
}

#[test]
fn invalid_soft_values_are_replaced_by_defaults_and_reported() {
    let files = basic_with_channel(
        1,
        &[
            ("Transmit Power", "Ludicrous"),
            ("CTCSS/DCS Decode", "D999N"),
            ("CTCSS/DCS Encode", "abc"),
            ("Band Width", "20K"),
            ("PTT Prohibit", "Maybe"),
            ("Busy Lock/TX Permit", "Whenever"),
        ],
    );
    let (codeplug, diags) = parse_ok(&files);
    assert_eq!(diags.count(Severity::Error), 0);
    let c = channel(&codeplug, "VHF Simplex");
    assert_eq!(c.power, Power::Default);
    assert_eq!(fm(c).rx_tone, None);
    assert_eq!(fm(c).tx_tone, None);
    assert_eq!(fm(c).bandwidth, FmSettings::WIDE);
    assert!(c.rx_only, "an unreadable PTT Prohibit must not enable TX");
    assert_eq!(c.tx_permit, TxPermit::ChannelFree, "the safer reading");
    let invalid = by_code(&diags, Code::InvalidValue);
    assert_eq!(invalid.len(), 6);
    let power = invalid
        .iter()
        .find(|d| d.location.column.as_deref() == Some("Transmit Power"))
        .unwrap();
    assert_eq!(power.location.line, Some(2));
    assert_eq!(power.change.as_ref().unwrap().before, "Ludicrous");
    assert!(power.help.is_some());
}

#[test]
fn unknown_references_are_dropped_with_a_warning() {
    let files = basic_replacing(
        "Zone.CSV",
        "Simplex\",\"VHF Simplex|UHF Simplex",
        "Simplex\",\"VHF Simplex|No Such Channel",
    );
    let files = {
        let mut f = files;
        let text = text_of(&f, "Channel.CSV").replacen(
            "\"Contact 1\",\"Group Call\",\"1\",\"ID12345678\",\"Always\"",
            "\"Missing TG\",\"Group Call\",\"1\",\"ID12345678\",\"Always\"",
            1,
        );
        f.put("Channel.CSV", text.into_bytes());
        f
    };
    let (codeplug, diags) = parse_ok(&files);
    assert_eq!(codeplug.zones[1].channels.len(), 1);
    let unresolved = by_code(&diags, Code::UnresolvedReference);
    assert_eq!(unresolved.len(), 2, "{unresolved:?}");
    assert!(unresolved.iter().all(|d| d.severity == Severity::Warning));
    let zone = unresolved
        .iter()
        .find(|d| d.location.file.as_deref() == Some("Zone.CSV"))
        .unwrap();
    assert!(zone.message.contains("No Such Channel"));
    assert_eq!(zone.location.column.as_deref(), Some("Zone Channel Member"));
    let contact = unresolved
        .iter()
        .find(|d| d.location.column.as_deref() == Some("Contact"))
        .unwrap();
    assert!(contact.message.contains("Missing TG"));
    assert_eq!(dmr(channel(&codeplug, "VHF Dig Rep C1S1")).talkgroup, None);
}

#[test]
fn same_name_needs_the_same_frequencies_to_be_a_duplicate() {
    // Two channels named alike on different frequencies are fine (zones list frequencies too);
    // the same name and frequencies twice is ambiguous.
    let files = basic_with_channel(2, &[("Channel Name", "VHF Simplex")]);
    let (codeplug, diags) = parse_ok(&files);
    assert_eq!(codeplug.channels.len(), 19);
    assert_eq!(codeplug.channels[1].id.as_str(), "vhf-simplex-2");
    assert!(by_code(&diags, Code::AmbiguousName).is_empty());

    let files = basic_with_channel(
        2,
        &[
            ("Channel Name", "VHF Simplex"),
            ("Receive Frequency", "146.52000"),
            ("Transmit Frequency", "146.52000"),
        ],
    );
    let (_, diags) = parse_ok(&files);
    let ambiguous = by_code(&diags, Code::AmbiguousName);
    assert_eq!(ambiguous.len(), 1);
    assert_eq!(ambiguous[0].location.line, Some(3));
    assert!(ambiguous[0].message.contains("line 2"));
}

#[test]
fn row_with_too_many_values_is_skipped_as_malformed() {
    let mut files = basic();
    let text = text_of(&files, "TalkGroups.CSV").replacen(
        "\"Contact 1\"",
        "\"Smith, Bob\",\"x\",\"y\"",
        1,
    );
    files.put("TalkGroups.CSV", text.into_bytes());
    let (codeplug, diags) = parse_ok(&files);
    // Quoted commas are fine, but the extra cells make the row longer than the header.
    assert_eq!(codeplug.talkgroups.len(), 9);
    assert_eq!(by_code(&diags, Code::CsvMalformed).len(), 1);
}

#[test]
fn files_are_read_from_one_folder_only() {
    let mut files = FileSet::new();
    files.put(
        "a/Channel.CSV",
        basic().get("Channel.CSV").unwrap().bytes.clone(),
    );
    for file in basic().iter() {
        files.put(&format!("b/{}", file.path), file.bytes.clone());
    }
    files.put("b/basic.rdt", b"\x00binary".to_vec());
    let (codeplug, diags) = parse_ok(&files);
    assert_eq!(codeplug.channels.len(), 19);
    assert!(
        codeplug.zones.is_empty(),
        "nothing is mixed in from folder b"
    );
    let duplicates = by_code(&diags, Code::DuplicateFile);
    assert_eq!(duplicates.len(), 1);
    let unused: Vec<&str> = by_code(&diags, Code::UnusedFile)
        .iter()
        .filter_map(|d| d.location.file.as_deref())
        .collect();
    assert!(unused.contains(&"b/Zone.CSV"), "{unused:?}");
    assert!(
        unused.contains(&"b/basic.rdt"),
        "binary codeplugs are mentioned"
    );
    assert!(
        by_code(&diags, Code::UnusedFile)
            .iter()
            .all(|d| d.severity == Severity::Info)
    );

    // A zip of the export folder works and has nothing unused.
    let mut nested = FileSet::new();
    for file in basic().iter() {
        nested.put(&format!("export/{}", file.path), file.bytes.clone());
    }
    let (codeplug, diags) = parse_ok(&nested);
    assert_eq!(codeplug.zones.len(), 3);
    assert!(by_code(&diags, Code::UnusedFile).is_empty());
}

#[test]
fn both_talkgroup_file_names_are_read() {
    let mut files = basic();
    let bytes = files.get("TalkGroups.CSV").unwrap().bytes.clone();
    let mut renamed = FileSet::new();
    for file in files.iter().filter(|f| f.path != "TalkGroups.CSV") {
        renamed.put(&file.path, file.bytes.clone());
    }
    renamed.put("ContactTalkGroups.CSV", bytes);
    let (codeplug, diags) = parse_ok(&renamed);
    assert_eq!(codeplug.talkgroups.len(), 10);
    assert_eq!(problems(&diags), 0);
    let (out, _) = generate(&codeplug);
    assert!(out.get("ContactTalkGroups.CSV").is_some());
    assert!(out.get("TalkGroups.CSV").is_none());
    files.put("ContactTalkGroups.CSV", b"x\n".to_vec());
    let (_, diags) = parse_ok(&files);
    assert!(
        by_code(&diags, Code::UnusedFile)
            .iter()
            .any(|d| d.location.file.as_deref() == Some("ContactTalkGroups.CSV"))
    );
}

// --- encoding ----------------------------------------------------------------------------------

#[test]
fn windows_1252_names_are_decoded_and_written_back() {
    // "Café" with "é" as the single Windows-1252 byte 0xE9, which is not valid UTF-8.
    let files = basic_with_channel(1, &[("Channel Name", "Café")]);
    let latin1: Vec<u8> = text_of(&files, "Channel.CSV")
        .chars()
        .map(|c| if c == 'é' { 0xE9 } else { c as u8 })
        .collect();
    assert!(std::str::from_utf8(&latin1).is_err());
    let mut files = files;
    files.put("Channel.CSV", latin1);
    let (codeplug, diags) = parse_ok(&files);
    assert_eq!(codeplug.channels[0].name, "Café");
    assert!(
        by_code(&diags, Code::EncodingDetected)
            .iter()
            .any(|d| d.message.contains("windows-1252"))
    );
    let mut cafe = codeplug.channels[0].clone();
    cafe.scan = ChannelScan::default();
    let (out, gen_diags) = generate(&codeplug_with(vec![cafe]));
    assert_eq!(problems(&gen_diags), 0, "{gen_diags:?}");
    let bytes = &out.get("Channel.CSV").unwrap().bytes;
    assert!(
        bytes.windows(5).any(|w| w == b"Caf\xE9\""),
        "é is one byte 0xE9"
    );
}

#[test]
fn utf8_input_is_read_as_utf8_and_override_is_honored() {
    let files = basic_with_channel(1, &[("Channel Name", "Café")]);
    let (codeplug, _) = parse_ok(&files);
    assert_eq!(codeplug.channels[0].name, "Café");

    let mut bytes = text_of(&basic(), "Channel.CSV")
        .replacen("VHF Simplex", "Zzz", 1)
        .into_bytes();
    let pos = bytes.windows(3).position(|w| w == b"Zzz").unwrap();
    bytes[pos] = 0xE8;
    let mut files = basic();
    files.put("Channel.CSV", bytes);
    let mut diags = Diagnostics::new();
    let options = ParseOptions {
        encoding: plungle_core::text::TextEncoding::from_label("windows-1250"),
    };
    let codeplug = driver().parse(&files, &options, &mut diags).unwrap();
    assert_eq!(codeplug.channels[0].name, "čzz");
}

#[test]
fn characters_outside_windows_1252_are_replaced_and_reported() {
    let (out, diags) = generate(&codeplug_with(vec![fm_channel("a", "Ω Radio", "146.52")]));
    let replaced = by_code(&diags, Code::EncodeReplaced);
    assert_eq!(replaced.len(), 1);
    assert_eq!(replaced[0].location.item.as_ref().unwrap().name, "Ω Radio");
    assert!(file_text(&out, "Channel.CSV").contains("\"? Radio\""));
}

// --- generating ------------------------------------------------------------------------------

/// The cell `column` of the data row whose channel name is `name` in generated Channel.CSV.
fn cell(files: &FileSet, name: &str, column: &str) -> String {
    let text = without_cr(&file_text(files, "Channel.CSV"));
    let header = cells_of(text.lines().next().unwrap());
    let i = header.iter().position(|h| h == column).unwrap();
    let row = text
        .lines()
        .find(|l| l.contains(&format!("\"{name}\"")))
        .unwrap_or_else(|| panic!("no row for {name}"));
    cells_of(row)[i].clone()
}

#[test]
fn generate_writes_the_six_files_and_an_index_even_for_an_empty_codeplug() {
    let (files, diags) = generate(&Codeplug::default());
    assert!(diags.is_empty(), "{diags:?}");
    assert_eq!(files.len(), 7);
    let (reference, _) = parse_ok(&basic());
    let _ = reference;
    for name in [
        "Channel.CSV",
        "RadioIDList.CSV",
        "Zone.CSV",
        "ScanList.CSV",
        "TalkGroups.CSV",
        "ReceiveGroupCallList.CSV",
    ] {
        let expected = text_of(&basic(), name);
        assert_eq!(
            without_cr(&file_text(&files, name)).lines().next(),
            expected.lines().next(),
            "{name}"
        );
        assert_eq!(without_cr(&file_text(&files, name)).lines().count(), 1);
    }
}

#[test]
fn power_is_rounded_down_to_an_anytone_level_and_reported() {
    let mut chans = Vec::new();
    for (id, name, rx, power) in [
        ("a", "Ten Watts", "146.52", Power::watts(10)),
        ("b", "Four Watts", "146.54", Power::watts(4)),
        ("c", "Half Watt", "146.56", Power::Milliwatts(500)),
        ("d", "Exact", "146.58", Power::Milliwatts(2500)),
        ("e", "Unset", "146.60", Power::Default),
        ("f", "Unset Too", "146.62", Power::Default),
    ] {
        let mut c = fm_channel(id, name, rx);
        c.power = power;
        chans.push(c);
    }
    let (files, diags) = generate(&codeplug_with(chans));
    assert_eq!(cell(&files, "Ten Watts", "Transmit Power"), "Turbo");
    assert_eq!(cell(&files, "Four Watts", "Transmit Power"), "Mid");
    assert_eq!(cell(&files, "Half Watt", "Transmit Power"), "Low");
    assert_eq!(cell(&files, "Exact", "Transmit Power"), "Mid");
    assert_eq!(
        cell(&files, "Unset", "Transmit Power"),
        "Low",
        "never more than intended"
    );

    let all = by_code(&diags, Code::ValueChanged);
    let changes: Vec<&Diagnostic> = all
        .iter()
        .copied()
        .filter(|d| !d.message.contains("no power setting"))
        .collect();
    assert_eq!(changes.len(), 3, "an exact level is not reported");
    let ten = changes.iter().find(|d| d.message.contains("10 W")).unwrap();
    assert_eq!(ten.change.as_ref().unwrap().after, "Turbo (7 W)");
    assert_eq!(ten.location.column.as_deref(), Some("Transmit Power"));
    let half = changes
        .iter()
        .find(|d| d.message.contains("0.5 W"))
        .unwrap();
    assert!(
        half.message.contains("more than requested"),
        "{}",
        half.message
    );
    // An unset power is mentioned once, as a warning naming the channels.
    let defaults: Vec<&Diagnostic> = all
        .iter()
        .copied()
        .filter(|d| d.message.contains("no power setting"))
        .collect();
    assert_eq!(defaults.len(), 1);
    assert_eq!(defaults[0].severity, Severity::Warning);
    assert!(
        defaults[0].message.contains("\"Unset\", \"Unset Too\""),
        "{}",
        defaults[0].message
    );
}

#[test]
fn tones_permits_and_bandwidth_are_written_in_the_cps_spelling() {
    let mut a = fm_channel("a", "Tones", "146.52");
    a.mode = Mode::Fm(FmSettings {
        bandwidth: FmSettings::NARROW,
        squelch: Squelch::Default,
        rx_tone: dcs("D023I"),
        tx_tone: ctcss("100.0"),
    });
    a.tx_permit = TxPermit::ChannelFree;
    let mut b = fm_channel("b", "Custom Tone", "146.54");
    b.mode = Mode::Fm(FmSettings {
        bandwidth: Frequency::from_khz(20),
        squelch: Squelch::Percent(40),
        rx_tone: ctcss("233.2"),
        tx_tone: ctcss("233.2"),
    });
    b.tx_permit = TxPermit::SameColorCode;
    let (files, diags) = generate(&codeplug_with(vec![a, b]));
    assert_eq!(cell(&files, "Tones", "CTCSS/DCS Decode"), "D023I");
    assert_eq!(cell(&files, "Tones", "CTCSS/DCS Encode"), "100.0");
    assert_eq!(cell(&files, "Tones", "Squelch Mode"), "CTCSS/DCS");
    assert_eq!(cell(&files, "Tones", "Band Width"), "12.5K");
    assert_eq!(cell(&files, "Tones", "Busy Lock/TX Permit"), "Channel Free");
    assert_eq!(cell(&files, "Custom Tone", "Custom CTCSS"), "233.2");
    assert_eq!(cell(&files, "Custom Tone", "Band Width"), "12.5K");
    assert_eq!(
        cell(&files, "Custom Tone", "Busy Lock/TX Permit"),
        "Channel Free"
    );
    // An analog channel written with a digital-only permit, and a 20 kHz channel, are reported.
    let columns: Vec<&str> = by_code(&diags, Code::ValueChanged)
        .iter()
        .filter_map(|d| d.location.column.as_deref())
        .collect();
    assert!(columns.contains(&"Busy Lock/TX Permit"), "{columns:?}");
    assert!(columns.contains(&"Band Width"), "{columns:?}");
    // The squelch level and the (default) timeouts have no column: information, once.
    let not_written = by_code(&diags, Code::DataNotWritten);
    assert_eq!(not_written.len(), 1);
    assert!(not_written[0].message.contains("squelch"));
    assert_eq!(not_written[0].severity, Severity::Info);
}

#[test]
fn tones_the_cps_cannot_hold_are_dropped_and_reported() {
    let mut high = fm_channel("a", "Too High", "146.52");
    high.mode = Mode::Fm(FmSettings {
        bandwidth: FmSettings::WIDE,
        squelch: Squelch::Default,
        rx_tone: None,
        tx_tone: ctcss("280.0"),
    });
    let mut two = fm_channel("b", "Two Custom", "146.54");
    two.mode = Mode::Fm(FmSettings {
        bandwidth: FmSettings::WIDE,
        squelch: Squelch::Default,
        rx_tone: ctcss("233.2"),
        tx_tone: ctcss("240.0"),
    });
    let (files, diags) = generate(&codeplug_with(vec![high, two]));
    assert_eq!(cell(&files, "Too High", "CTCSS/DCS Encode"), "Off");
    assert_eq!(cell(&files, "Two Custom", "CTCSS/DCS Encode"), "240.0");
    assert_eq!(cell(&files, "Two Custom", "CTCSS/DCS Decode"), "Off");
    assert_eq!(cell(&files, "Two Custom", "Custom CTCSS"), "240.0");
    let changes: Vec<&Diagnostic> = by_code(&diags, Code::ValueChanged)
        .into_iter()
        .filter(|d| d.location.column.as_deref() != Some("Transmit Power"))
        .collect();
    assert_eq!(changes.len(), 2);
    assert!(changes.iter().all(|d| d.severity == Severity::Warning));
    assert!(changes.iter().all(|d| d.change.is_some()));
}

#[test]
fn am_channels_long_names_and_duplicates_are_reported_when_generating() {
    let mut am = fm_channel("am", "Airband", "121.5");
    am.mode = Mode::Am(Default::default());
    let long = fm_channel("long", "A Very Long Channel Name", "146.52");
    let first = fm_channel("t1", "Twin", "146.54");
    let mut second = fm_channel("t2", "TWIN", "146.54");
    second.id = Id::new("t2");
    let other_freq = fm_channel("t3", "Twin", "146.56");
    let mut codeplug = codeplug_with(vec![am, long, first, second, other_freq]);
    codeplug.zones.push(plungle_core::model::Zone {
        id: Id::new("z"),
        name: "A Zone With A Long Name".into(),
        channels: vec![Id::new("am"), Id::new("long"), Id::new("t2")],
        provenance: None,
        extras: Extras::new(),
    });
    let (files, diags) = generate(&codeplug);

    let dropped = by_code(&diags, Code::ItemDropped);
    assert_eq!(dropped.len(), 1, "{dropped:?}");
    assert!(dropped[0].message.contains("Airband"));
    assert_eq!(dropped[0].severity, Severity::Error);

    let truncated = by_code(&diags, Code::NameTruncated);
    assert!(truncated.iter().any(|d| {
        let c = d.change.as_ref().unwrap();
        c.before == "A Very Long Channel Name" && c.after == "A Very Long Chan"
    }));
    assert!(
        truncated
            .iter()
            .any(|d| d.change.as_ref().unwrap().before == "A Zone With A Long Name")
    );
    // Same name and frequencies (ignoring case) needs a number; the same name on another
    // frequency does not.
    let renamed = by_code(&diags, Code::NameRenamed);
    assert_eq!(renamed.len(), 1, "{renamed:?}");
    assert_eq!(renamed[0].change.as_ref().unwrap().after, "TWIN 2");
    let channels = without_cr(&file_text(&files, "Channel.CSV"));
    assert!(channels.contains("\"Twin\",\"146.56000\""));

    // The zone lost the AM channel; its members use the final names with their frequencies.
    let refs = by_code(&diags, Code::ReferenceDropped);
    assert_eq!(refs.len(), 1);
    assert!(refs[0].message.contains("Airband"));
    let zones = without_cr(&file_text(&files, "Zone.CSV"));
    let row = zones.lines().nth(1).unwrap();
    assert!(
        row.contains("\"A Zone With A Lo\",\"A Very Long Chan|TWIN 2\",\"146.52000|146.54000\""),
        "{row}"
    );
}

#[test]
fn too_many_channels_keeps_the_first_4000_and_names_the_rest() {
    let channels: Vec<Channel> = (0..4100)
        .map(|n| fm_channel(&format!("c{n}"), &format!("Ch {n:04}"), "146.52"))
        .collect();
    let (files, diags) = generate(&codeplug_with(channels));
    let text = without_cr(&file_text(&files, "Channel.CSV"));
    assert_eq!(text.lines().count(), 1 + 4000);
    assert!(text.contains("\"Ch 3999\""));
    assert!(!text.contains("\"Ch 4000\""));
    let dropped = by_code(&diags, Code::ItemDropped);
    assert_eq!(dropped.len(), 1);
    assert!(dropped[0].message.contains("100"), "{}", dropped[0].message);
    assert!(dropped[0].message.contains("\"Ch 4000\""));
    assert!(
        dropped[0].message.contains("and 92 more"),
        "{}",
        dropped[0].message
    );
}

#[test]
fn channels_outside_the_radio_bands_are_left_out() {
    let hf = fm_channel("hf", "Twenty Meters", "14.2");
    let mut zero = fm_channel("zero", "Zero", "146.52");
    zero.rx_frequency = Frequency::from_hz(0);
    let ok = fm_channel("ok", "Fine", "146.52");
    // Receive only with an unusable TX frequency: kept, TX replaced by RX (reported).
    let mut listen = fm_channel("listen", "Listen", "146.94");
    listen.rx_only = true;
    listen.tx_frequency = Frequency::from_hz(0);
    // Finer than 10 Hz.
    let mut odd = fm_channel("odd", "Odd", "146.56");
    odd.rx_frequency = Frequency::from_hz(146_560_005);
    let (files, diags) = generate(&codeplug_with(vec![hf, zero, ok, listen, odd]));
    let text = without_cr(&file_text(&files, "Channel.CSV"));
    assert_eq!(text.lines().count(), 4, "{text}");
    let dropped = by_code(&diags, Code::ItemDropped);
    assert_eq!(dropped.len(), 2);
    assert!(
        dropped[0].message.contains("14.2 MHz"),
        "{}",
        dropped[0].message
    );
    assert!(
        dropped[0].message.contains("136-174 MHz"),
        "{}",
        dropped[0].message
    );
    assert_eq!(cell(&files, "Listen", "Transmit Frequency"), "146.94000");
    assert_eq!(cell(&files, "Odd", "Receive Frequency"), "146.56001");
    let changed: Vec<&Diagnostic> = by_code(&diags, Code::ValueChanged)
        .into_iter()
        .filter(|d| d.location.column.as_deref() != Some("Transmit Power"))
        .collect();
    assert_eq!(changed.len(), 2);
    assert!(changed.iter().all(|d| d.severity == Severity::Warning));
    // Every channel of both fixtures is within the declared ranges.
    let ranges = driver().info().limits.frequency_ranges;
    for dir in [BASIC, RMHAM] {
        let (codeplug, _) = parse_ok(&load(dir));
        for c in &codeplug.channels {
            for f in [c.rx_frequency, c.tx_frequency] {
                assert!(
                    ranges.iter().any(|(lo, hi)| f >= *lo && f <= *hi),
                    "{} {f}",
                    c.name
                );
            }
        }
    }
}

fn digital(id: &str, name: &str, talkgroup: Option<&str>, list: Option<&str>) -> Channel {
    let mut c = fm_channel(id, name, "438.7");
    c.mode = Mode::Dmr(DmrSettings {
        timeslot: Timeslot::Two,
        color_code: ColorCode::new(3).unwrap(),
        talkgroup: talkgroup.map(Id::new),
        talkgroup_list: list.map(Id::new),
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

#[test]
fn digital_channels_get_contact_radio_id_and_the_analog_default_contact() {
    let mut codeplug = codeplug_with(vec![
        digital("d", "DMR One", Some("local"), None),
        digital("e", "DMR List", None, Some("list")),
        digital("f", "DMR None", None, None),
        fm_channel("a", "Analog", "146.52"),
    ]);
    codeplug.talkgroups = vec![
        talkgroup("local", "Local", 2),
        talkgroup("wide", "Wide", 91),
    ];
    codeplug
        .talkgroup_lists
        .push(plungle_core::model::TalkgroupList {
            id: Id::new("list"),
            name: "All".into(),
            talkgroups: vec![Id::new("wide"), Id::new("local")],
            provenance: None,
            extras: Extras::new(),
        });
    codeplug.radio_ids.push(plungle_core::model::RadioId {
        id: Id::new("me"),
        name: "Me".into(),
        number: DmrNumber::new(3_108_000).unwrap(),
        provenance: None,
        extras: Extras::new(),
    });
    let (files, diags) = generate(&codeplug);
    assert_eq!(cell(&files, "DMR One", "Contact"), "Local");
    assert_eq!(cell(&files, "DMR One", "Contact TG/DMR ID"), "2");
    assert_eq!(cell(&files, "DMR One", "Color Code"), "3");
    assert_eq!(cell(&files, "DMR One", "Slot"), "2");
    assert_eq!(cell(&files, "DMR One", "Radio ID"), "Me");
    assert_eq!(cell(&files, "DMR One", "Channel Type"), "D-Digital");
    assert_eq!(cell(&files, "DMR One", "Band Width"), "12.5K");
    assert_eq!(cell(&files, "DMR One", "Receive Group List"), "None");
    assert_eq!(cell(&files, "DMR One", "Busy Lock/TX Permit"), "Always");
    // No transmit contact: the first member of the receive group list is used, and reported.
    assert_eq!(cell(&files, "DMR List", "Contact"), "Wide");
    assert_eq!(cell(&files, "DMR List", "Receive Group List"), "All");
    assert_eq!(cell(&files, "DMR None", "Contact"), "");
    let inferred: Vec<&Diagnostic> = by_code(&diags, Code::ValueChanged)
        .into_iter()
        .filter(|d| d.message.contains("transmit contact"))
        .collect();
    assert_eq!(inferred.len(), 1);
    assert_eq!(inferred[0].severity, Severity::Warning);
    assert_eq!(inferred[0].location.item.as_ref().unwrap().name, "DMR List");
    assert_eq!(inferred[0].change.as_ref().unwrap().after, "Wide");
    // The CPS fills analog channels with the first contact and the first radio ID.
    assert_eq!(cell(&files, "Analog", "Contact"), "Local");
    assert_eq!(cell(&files, "Analog", "Radio ID"), "Me");
    assert_eq!(cell(&files, "Analog", "Color Code"), "1");
    assert_eq!(
        without_cr(&file_text(&files, "RadioIDList.CSV"))
            .lines()
            .nth(1)
            .unwrap(),
        "\"1\",\"3108000\",\"Me\""
    );
    assert_eq!(
        without_cr(&file_text(&files, "ReceiveGroupCallList.CSV"))
            .lines()
            .nth(1)
            .unwrap(),
        "\"1\",\"All\",\"Wide|Local\",\"91|2\""
    );
}

#[test]
fn a_codeplug_without_radio_ids_is_reported_and_no_id_is_invented() {
    let codeplug = codeplug_with(vec![digital("d", "DMR One", None, None)]);
    let (files, diags) = generate(&codeplug);
    assert_eq!(cell(&files, "DMR One", "Radio ID"), "");
    assert_eq!(
        without_cr(&file_text(&files, "RadioIDList.CSV"))
            .lines()
            .count(),
        1
    );
    assert!(
        by_code(&diags, Code::DefaultApplied)
            .iter()
            .any(|d| d.message.contains("no radio ID"))
    );
}

#[test]
fn list_overflow_dangling_references_and_reserved_names_are_reported() {
    let talkgroups: Vec<Talkgroup> = (1..=70u32)
        .map(|n| talkgroup(&format!("tg{n}"), &format!("TG {n}"), n))
        .collect();
    let mut members: Vec<Id> = talkgroups.iter().map(|t| t.id.clone()).collect();
    members.push(Id::new("ghost"));
    let mut codeplug = codeplug_with(vec![fm_channel("a", "A", "146.52")]);
    codeplug.talkgroups = talkgroups;
    for (id, name) in [("big", "Big List"), ("none", "none"), ("n2", "NONE")] {
        codeplug
            .talkgroup_lists
            .push(plungle_core::model::TalkgroupList {
                id: Id::new(id),
                name: name.into(),
                talkgroups: if id == "big" { members.clone() } else { vec![] },
                provenance: None,
                extras: Extras::new(),
            });
    }
    codeplug.channels[0].scan.scan_list = Some(Id::new("ghost-scan"));
    codeplug.channels[0].tx_timeout = Timeout::Seconds(120);
    codeplug.channels[0].scan.skip_all = true;
    let (files, diags) = generate(&codeplug);
    let row = without_cr(&file_text(&files, "ReceiveGroupCallList.CSV"));
    let big = row.lines().nth(1).unwrap();
    assert_eq!(big.split("\",\"").nth(2).unwrap().split('|').count(), 64);
    let refs = by_code(&diags, Code::ReferenceDropped);
    assert!(
        refs.iter()
            .any(|d| d.message.contains("last 6") && d.message.contains("\"TG 70\""))
    );
    assert!(refs.iter().any(|d| d.message.contains("ghost")));
    assert!(refs.iter().any(|d| d.message.contains("scan list")));
    // "None" in a channel's list cell means "no list", so such lists are renamed, then numbered.
    let renamed: Vec<String> = by_code(&diags, Code::NameRenamed)
        .iter()
        .map(|d| d.change.as_ref().unwrap().after.clone())
        .collect();
    assert_eq!(renamed, ["none 2", "NONE 3"]);
    // Timeouts and skip flags have no CSV column: information.
    let not_written = by_code(&diags, Code::DataNotWritten);
    assert_eq!(not_written.len(), 2);
    assert!(not_written.iter().all(|d| d.severity == Severity::Info));
}

// --- across drivers --------------------------------------------------------------------------

fn opengd77() -> &'static dyn Driver {
    drivers::find("opengd77_rt3s").unwrap()
}

fn opengd77_fixture() -> FileSet {
    let mut files = FileSet::new();
    let root = format!("{FIXTURES}/opengd77_rt3s/basic");
    for entry in std::fs::read_dir(root).unwrap() {
        let entry = entry.unwrap();
        files.put(
            &entry.file_name().to_string_lossy(),
            std::fs::read(entry.path()).unwrap(),
        );
    }
    files
}

/// What the transmitter does must survive a conversion: frequencies, tones, receive-only, and a
/// power that is not higher; DMR color code, timeslot and the talkgroup's number.
fn assert_same_transmit_settings(from: &Codeplug, to: &Codeplug, lowest_mw: u32) {
    assert_eq!(from.channels.len(), to.channels.len());
    for (a, b) in from.channels.iter().zip(&to.channels) {
        assert_eq!(a.rx_frequency, b.rx_frequency, "{}", a.name);
        assert_eq!(a.tx_frequency, b.tx_frequency, "{}", a.name);
        assert_eq!(a.rx_only, b.rx_only, "{}", a.name);
        if let (Power::Milliwatts(source), Power::Milliwatts(result)) = (a.power, b.power) {
            // Below the target's lowest level the lowest one is used (reported as higher).
            assert!(
                result <= source || result == lowest_mw,
                "{}: {result} mW > {source} mW",
                a.name
            );
        }
        match (&a.mode, &b.mode) {
            (Mode::Fm(x), Mode::Fm(y)) => {
                assert_eq!(x.rx_tone, y.rx_tone, "{}", a.name);
                assert_eq!(x.tx_tone, y.tx_tone, "{}", a.name);
                assert_eq!(x.bandwidth, y.bandwidth, "{}", a.name);
            }
            (Mode::Dmr(x), Mode::Dmr(y)) => {
                assert_eq!(x.color_code, y.color_code, "{}", a.name);
                assert_eq!(x.timeslot, y.timeslot, "{}", a.name);
                let number = |cp: &Codeplug, id: &Option<Id>| {
                    id.as_ref().map(|i| cp.talkgroup(i).unwrap().number)
                };
                // A channel with only a TG list gets a transmit contact (reported).
                if x.talkgroup.is_some() {
                    assert_eq!(
                        number(from, &x.talkgroup),
                        number(to, &y.talkgroup),
                        "{}",
                        a.name
                    );
                }
            }
            other => panic!("{}: mode changed: {other:?}", a.name),
        }
    }
}

#[test]
fn anytone_to_opengd77_keeps_frequencies_tones_and_never_raises_power() {
    for dir in [BASIC, RMHAM] {
        let (source, _) = parse_ok(&load(dir));
        let mut diags = Diagnostics::new();
        let files = opengd77()
            .generate(&source, &GenerateOptions::default(), &mut diags)
            .unwrap();
        // The only error is the 1.25 m channel of the RMHAM sample, which OpenGD77 cannot hold.
        let dropped = by_code(&diags, Code::ItemDropped);
        assert_eq!(dropped.len(), usize::from(dir == RMHAM), "{dir}");
        assert_eq!(diags.count(Severity::Error), dropped.len(), "{dir}");
        let mut kept = source.clone();
        kept.channels.retain(|c| c.name != "Guy 220");
        let mut parse_diags = Diagnostics::new();
        let back = opengd77()
            .parse(&files, &ParseOptions::default(), &mut parse_diags)
            .unwrap();
        assert_same_transmit_settings(&kept, &back, 50);
        // Anytone-only things are reported as not written, not lost silently.
        assert!(!by_code(&diags, Code::DataNotWritten).is_empty(), "{dir}");
    }
}

#[test]
fn power_conversion_does_not_exceed_the_source() {
    let (source, _) = parse_ok(&basic());
    let mut diags = Diagnostics::new();
    let files = opengd77()
        .generate(&source, &GenerateOptions::default(), &mut diags)
        .unwrap();
    let back = opengd77()
        .parse(&files, &ParseOptions::default(), &mut Diagnostics::new())
        .unwrap();
    // High (5 W) stays 5 W; Mid (2.5 W) goes to the 2 W level and is reported.
    assert_eq!(channel(&back, "VHF Simplex").power, Power::watts(5));
    assert_eq!(channel(&back, "VHF Mid DCS").power, Power::watts(2));
    assert!(
        by_code(&diags, Code::ValueChanged)
            .iter()
            .any(|d| d.change.as_ref().is_some_and(|c| c.before == "2.5 W"))
    );
}

#[test]
fn opengd77_to_anytone_keeps_frequencies_tones_and_never_raises_power() {
    let (source, _) = {
        let mut diags = Diagnostics::new();
        let cp = opengd77()
            .parse(&opengd77_fixture(), &ParseOptions::default(), &mut diags)
            .unwrap();
        (cp, diags)
    };
    let (files, diags) = generate(&source);
    assert_eq!(diags.count(Severity::Error), 0, "{diags:?}");
    let (back, back_diags) = parse_ok(&files);
    assert_eq!(problems(&back_diags), 0, "{back_diags:?}");
    assert_same_transmit_settings(&source, &back, 1000);
    // OpenGD77 names are at most 15 characters, so nothing needed shortening.
    assert!(by_code(&diags, Code::NameTruncated).is_empty());
    // The OpenGD77 timeouts and squelch levels have no Anytone column: reported.
    assert!(
        by_code(&diags, Code::DataNotWritten)
            .iter()
            .any(|d| d.message.contains("timeout"))
    );
    // DMR channels that used only a TG list now have a transmit contact.
    let list_only = back
        .channels
        .iter()
        .find(|c| c.name == "D Rep C1S1")
        .unwrap();
    assert!(dmr(list_only).talkgroup.is_some());
    assert!(dmr(list_only).talkgroup_list.is_some());
    // And a second Anytone round trip of the result is stable.
    let (again, _) = generate(&back);
    for file in files.iter() {
        assert_eq!(
            file_text(&again, &file.path),
            file_text(&files, &file.path),
            "{}",
            file.path
        );
    }
}

// --- robustness ------------------------------------------------------------------------------

#[test]
fn truncated_and_corrupted_files_never_panic() {
    let original = basic();
    for name in [
        "Channel.CSV",
        "Zone.CSV",
        "ScanList.CSV",
        "TalkGroups.CSV",
        "ReceiveGroupCallList.CSV",
        "RadioIDList.CSV",
    ] {
        let bytes = original.get(name).unwrap().bytes.clone();
        for length in (0..=bytes.len()).filter(|n| n % 523 == 0 || *n + 3 >= bytes.len()) {
            let mut files = original.clone();
            files.put(name, bytes[..length].to_vec());
            if let (Ok(codeplug), _) = parse(&files) {
                let _ = generate(&codeplug);
            }
        }
        for replacement in [b'"', b'|', 0xFF, b'\n', b','] {
            for position in (0..bytes.len()).step_by(389) {
                let mut damaged = bytes.clone();
                damaged[position] = replacement;
                let mut files = original.clone();
                files.put(name, damaged);
                if let (Ok(codeplug), _) = parse(&files) {
                    let _ = generate(&codeplug);
                }
            }
        }
    }
    let mut empty = FileSet::new();
    empty.put("Channel.CSV", Vec::new());
    let (result, diags) = parse(&empty);
    assert!(
        result.is_ok(),
        "an empty Channel.CSV gives no channels, not a crash"
    );
    assert!(!by_code(&diags, Code::CsvMalformed).is_empty());
}

// --- review fixes: TX permission and kept headers -------------------------------------------

#[test]
fn tx_prohibit_is_read_as_ptt_prohibit() {
    let mut files = basic();
    let text = text_of(&files, "Channel.CSV").replacen("\"PTT Prohibit\"", "\"TX Prohibit\"", 1);
    files.put("Channel.CSV", text.into_bytes());
    let (codeplug, diags) = parse_ok(&files);
    assert!(channel(&codeplug, "UHF RX Only").rx_only);
    assert!(channel(&codeplug, "UHF Dig Alt ID").rx_only);
    assert!(by_code(&diags, Code::UnknownColumn).is_empty());
    assert_eq!(problems(&diags), 0, "{diags:?}");
    // And it is written back under the header's own name.
    let (out, _) = generate(&codeplug);
    assert_eq!(cell(&out, "UHF RX Only", "TX Prohibit"), "On");
}

#[test]
fn a_header_without_a_prohibit_column_warns_that_tx_permission_is_unknown() {
    let mut files = basic();
    let text = text_of(&files, "Channel.CSV").replacen("\"PTT Prohibit\"", "\"Something Else\"", 1);
    files.put("Channel.CSV", text.into_bytes());
    let (_, diags) = parse_ok(&files);
    let missing: Vec<&Diagnostic> = by_code(&diags, Code::MissingColumn)
        .into_iter()
        .filter(|d| d.location.column.as_deref() == Some("PTT Prohibit"))
        .collect();
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].severity, Severity::Warning);
    assert!(
        missing[0].message.contains("receive only"),
        "{}",
        missing[0].message
    );
}

#[test]
fn a_kept_header_that_lacks_modeled_columns_gets_them_added() {
    let (mut codeplug, _) = parse_ok(&basic());
    let header = text_of(&basic(), "Channel.CSV")
        .lines()
        .next()
        .unwrap()
        .to_string();
    let reduced = header
        .replace("\"PTT Prohibit\",", "")
        .replace("\"Transmit Power\",", "");
    codeplug
        .extras
        .get_mut("anytone_x78")
        .unwrap()
        .insert("Channel.CSV header".into(), reduced);
    let (files, diags) = generate(&codeplug);
    let added: Vec<&Diagnostic> = by_code(&diags, Code::DefaultApplied)
        .into_iter()
        .filter(|d| d.message.contains("PTT Prohibit"))
        .collect();
    assert_eq!(added.len(), 1);
    assert!(added[0].message.contains("Transmit Power"));
    // The receive-only channel is still receive only after another read.
    assert_eq!(cell(&files, "UHF RX Only", "PTT Prohibit"), "On");
    let (back, _) = parse_ok(&files);
    assert!(channel(&back, "UHF RX Only").rx_only);
    assert_eq!(channel(&back, "VHF Low CTCSS").power, Power::watts(1));
}

#[test]
fn scan_lists_honor_a_decimal_comma_file() {
    // Two channels named alike: only their frequencies tell the scan list members apart.
    let mut files = basic_with_channel(2, &[("Channel Name", "VHF Simplex")]);
    let text = text_of(&files, "ScanList.CSV")
        .replace("VHF Simplex|UHF Simplex", "VHF Simplex|VHF Simplex")
        .replace("\",\"", "\";\"")
        .replace('.', ",");
    files.put("ScanList.CSV", text.into_bytes());
    let (codeplug, diags) = parse_ok(&files);
    let members = &codeplug.scan_lists[1].channels;
    assert_eq!(members.len(), 2, "{diags:?}");
    assert_ne!(members[0], members[1]);
}

#[test]
fn pipes_in_names_are_replaced_and_a_contact_called_none_is_renamed() {
    let mut codeplug = codeplug_with(vec![
        fm_channel("a", "A|B", "146.52"),
        digital("d", "DMR One", Some("tg"), None),
    ]);
    codeplug.talkgroups = vec![talkgroup("tg", "None", 2)];
    codeplug.zones.push(plungle_core::model::Zone {
        id: Id::new("z"),
        name: "Zone|X".into(),
        channels: vec![Id::new("a"), Id::new("d")],
        provenance: None,
        extras: Extras::new(),
    });
    let (files, diags) = generate(&codeplug);
    let renamed: Vec<String> = by_code(&diags, Code::NameRenamed)
        .iter()
        .map(|d| d.change.as_ref().unwrap().after.clone())
        .collect();
    assert!(renamed.contains(&"A/B".to_string()), "{renamed:?}");
    assert!(renamed.contains(&"Zone/X".to_string()), "{renamed:?}");
    assert!(renamed.contains(&"None 2".to_string()), "{renamed:?}");
    // Reading the result back keeps the zone's two members and the channel's contact.
    let (back, back_diags) = parse_ok(&files);
    assert_eq!(problems(&back_diags), 0, "{back_diags:?}");
    assert_eq!(back.zones[0].channels.len(), 2);
    assert!(dmr(channel(&back, "DMR One")).talkgroup.is_some());
}

#[test]
fn d578_layout_warns_that_power_levels_are_d878_wattages() {
    let (codeplug, _) = parse_ok(&load(RMHAM));
    let (_, diags) = generate(&codeplug);
    let warnings: Vec<&Diagnostic> = by_code(&diags, Code::ValueChanged)
        .into_iter()
        .filter(|d| d.message.contains("D578UV"))
        .collect();
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].severity, Severity::Warning);
    // The 878 layout has no such warning.
    let (codeplug, _) = parse_ok(&basic());
    let (_, diags) = generate(&codeplug);
    assert!(
        by_code(&diags, Code::ValueChanged)
            .iter()
            .all(|d| !d.message.contains("D578UV"))
    );
    assert!(
        driver()
            .info()
            .radios
            .iter()
            .any(|r| r.contains("D578UV") && r.contains("power levels unverified"))
    );
}

#[test]
fn a_radio_id_that_is_not_written_is_reported() {
    let mut codeplug = codeplug_with(vec![digital("d", "DMR One", None, None)]);
    for n in 0..252u32 {
        codeplug.radio_ids.push(plungle_core::model::RadioId {
            id: Id::new(format!("id{n}")),
            name: format!("ID {n}"),
            number: DmrNumber::new(n + 1).unwrap(),
            provenance: None,
            extras: Extras::new(),
        });
    }
    if let Mode::Dmr(settings) = &mut codeplug.channels[0].mode {
        settings.radio_id = Some(Id::new("id251"));
    }
    let (files, diags) = generate(&codeplug);
    assert_eq!(cell(&files, "DMR One", "Radio ID"), "ID 0");
    let dropped: Vec<&Diagnostic> = by_code(&diags, Code::ReferenceDropped)
        .into_iter()
        .filter(|d| d.message.contains("radio ID"))
        .collect();
    assert_eq!(dropped.len(), 1);
    assert_eq!(dropped[0].severity, Severity::Warning);
    assert_eq!(dropped[0].change.as_ref().unwrap().before, "ID 251");
    assert_eq!(dropped[0].change.as_ref().unwrap().after, "ID 0");
}

#[test]
fn kept_channel_numbers_never_pass_4000() {
    let (mut codeplug, _) = parse_ok(&basic());
    // Pretend the last channel sat in slot 4000 and the one before it too far along.
    let n = codeplug.channels.len();
    for (i, c) in codeplug.channels.iter_mut().enumerate().skip(n - 3) {
        c.extras
            .entry("anytone_x78".into())
            .or_default()
            .insert("No.".into(), (3999 + i - (n - 3)).to_string());
    }
    let (files, diags) = generate(&codeplug);
    let numbered: Vec<&Diagnostic> = by_code(&diags, Code::DefaultApplied)
        .into_iter()
        .filter(|d| d.location.column.as_deref() == Some("No."))
        .collect();
    assert_eq!(numbered.len(), 1);
    assert_eq!(numbered[0].severity, Severity::Info);
    let (back, _) = parse_ok(&files);
    assert_eq!(
        back.channels.len(),
        n,
        "no channel collides with the VFO rows"
    );
    assert_eq!(cell(&files, "VHF Simplex", "No."), "1");
}
