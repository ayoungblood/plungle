//! Tests of the Ailunce HD1 CPS driver (`ailunce_hd1`) against the real export in
//! `fixtures/ailunce_hd1/basic/` (HD1(GPS) CPS v3.03) and against hand-made broken input.

// Integration tests are outside `cfg(test)`, so clippy.toml's allowances do not apply.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use plungle_core::bandplan::Bandplan;
use plungle_core::diagnostics::{Code, Diagnostic, Diagnostics, Fatal, Severity};
use plungle_core::drivers::{self, Detection, Driver, GenerateOptions, ParseOptions};
use plungle_core::json;
use plungle_core::model::{
    CallType, Channel, ChannelScan, Codeplug, DmrSettings, Extras, FmSettings, Id, Mode, RadioId,
    ScanList, Talkgroup, TalkgroupList, TxPermit, Zone,
};
use plungle_core::ops::{self, ImportOptions};
use plungle_core::package::FileSet;
use plungle_core::values::{
    ColorCode, CtcssTone, DcsCode, DmrNumber, Frequency, Power, Squelch, Timeout, Timeslot, Tone,
};

const FIXTURE_DIR: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/ailunce_hd1/basic"
);
const OPENGD77_DIR: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/opengd77_rt3s/basic"
);
const FILES: [&str; 3] = ["Channels.csv", "Contacts.csv", "PriorityContacts.csv"];

// --- helpers ---------------------------------------------------------------------------------

fn driver() -> &'static dyn Driver {
    drivers::find("ailunce_hd1").expect("driver is registered")
}

fn opengd77() -> &'static dyn Driver {
    drivers::find("opengd77_rt3s").expect("driver is registered")
}

fn fixture_bytes(name: &str) -> Vec<u8> {
    std::fs::read(format!("{FIXTURE_DIR}/{name}")).expect("fixture file")
}

fn fixture_text(name: &str) -> String {
    String::from_utf8(fixture_bytes(name)).expect("fixture is ASCII")
}

fn fixture() -> FileSet {
    let mut files = FileSet::new();
    for name in FILES {
        files.put(name, fixture_bytes(name));
    }
    files
}

fn opengd77_fixture() -> FileSet {
    let mut files = FileSet::new();
    for entry in std::fs::read_dir(OPENGD77_DIR).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().to_string();
        files.put(&name, std::fs::read(entry.path()).unwrap());
    }
    files
}

/// The fixture with some files replaced by the given text.
fn fixture_with(replacements: &[(&str, &str)]) -> FileSet {
    let mut files = fixture();
    for (name, text) in replacements {
        files.put(name, text.as_bytes().to_vec());
    }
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

fn generate(codeplug: &Codeplug) -> (FileSet, Diagnostics) {
    let mut diags = Diagnostics::new();
    let files = driver()
        .generate(codeplug, &GenerateOptions::default(), &mut diags)
        .expect("generate succeeds");
    (files, diags)
}

fn file_text(files: &FileSet, name: &str) -> String {
    let bytes = &files.get(name).expect("file was written").bytes;
    String::from_utf8_lossy(bytes).into_owned()
}

fn without_cr(text: &str) -> String {
    text.replace('\r', "")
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

fn extra<'a>(channel: &'a Channel, key: &str) -> Option<&'a str> {
    channel
        .extras
        .get("ailunce_hd1")?
        .get(key)
        .map(String::as_str)
}

/// Lines of the fixture's Channels.csv: 0 is the header, 1-2 the VFO rows, then channel n on line
/// n + 2. Channel 1 is an analog simplex channel; channel 17 a digital one with a contact and a
/// group list of three.
const ANALOG_LINE: usize = 3;
const DIGITAL_LINE: usize = 19;
fn fixture_line(index: usize) -> String {
    fixture_text("Channels.csv")
        .lines()
        .nth(index)
        .unwrap()
        .to_string()
}

/// One Channels.csv row: the fixture's analog (`false`) or digital row with `overrides` (column
/// name, text) applied. "Tx Authority" is the first such column, "Tx Authority 2" the second.
fn row(digital: bool, overrides: &[(&str, &str)]) -> String {
    let header = fixture_line(0);
    let columns: Vec<&str> = header.split(',').collect();
    let base = fixture_line(if digital { DIGITAL_LINE } else { ANALOG_LINE });
    let mut cells: Vec<String> = base.split(',').map(str::to_string).collect();
    for (column, value) in overrides {
        let (name, nth) = column
            .strip_suffix(" 2")
            .filter(|n| *n == "Tx Authority")
            .map_or((*column, 0), |n| (n, 1));
        let index = columns
            .iter()
            .enumerate()
            .filter(|(_, c)| **c == name)
            .nth(nth)
            .unwrap_or_else(|| panic!("no column {column}"))
            .0;
        cells[index] = value.to_string();
    }
    cells.join(",")
}

/// Channels.csv text from rows (after the header and the two VFO rows).
fn channels_csv(rows: &[String]) -> String {
    let mut lines = vec![fixture_line(0), fixture_line(1), fixture_line(2)];
    lines.extend(rows.iter().cloned());
    lines.join("\n") + "\n"
}

fn parse_rows(rows: &[String]) -> (Codeplug, Diagnostics) {
    parse_ok(&fixture_with(&[("Channels.csv", &channels_csv(rows))]))
}

fn fm_channel(id: &str, name: &str, rx: &str) -> Channel {
    Channel {
        id: Id::new(id),
        name: name.to_string(),
        rx_frequency: mhz(rx),
        tx_frequency: mhz(rx),
        rx_only: false,
        power: Power::Default,
        tx_timeout: Timeout::Off,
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
    let mut ch = fm_channel(id, name, rx);
    ch.mode = Mode::Dmr(DmrSettings {
        timeslot: Timeslot::One,
        color_code: ColorCode::new(1).unwrap(),
        talkgroup: None,
        talkgroup_list: None,
        radio_id: None,
    });
    ch
}

fn talkgroup(id: &str, name: &str, number: u32, call_type: CallType) -> Talkgroup {
    Talkgroup {
        id: Id::new(id),
        name: name.to_string(),
        number: DmrNumber::new(number).unwrap(),
        call_type,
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

/// The data rows (after the header and VFO rows) of generated Channels.csv, as cells.
fn channel_rows(files: &FileSet) -> Vec<Vec<String>> {
    without_cr(&file_text(files, "Channels.csv"))
        .lines()
        .skip(3)
        .map(|l| l.split(',').map(str::to_string).collect())
        .collect()
}

// --- registration and detection --------------------------------------------------------------

#[test]
fn driver_is_registered_with_limits() {
    let info = driver().info();
    assert_eq!(info.id, "ailunce_hd1");
    assert!(info.can_parse && info.can_generate);
    assert_eq!(info.limits.channels, Some(3000));
    assert_eq!(info.limits.channel_name_len, Some(14));
    assert_eq!(info.limits.talkgroups_per_list, Some(33));
    // Not declared: no source for the radio's coverage, and the CSV has no zones.
    assert!(info.limits.frequency_ranges.is_empty());
    assert_eq!(info.limits.zones, None);
    assert_eq!(
        info.files,
        ["Channels.csv", "Contacts.csv", "PriorityContacts.csv"]
    );
    assert!(drivers::all().iter().any(|d| d.info().id == "ailunce_hd1"));
}

#[test]
fn detects_its_own_export_and_not_opengd77s() {
    assert_eq!(driver().detect(&fixture()), Detection::Certain);
    assert_eq!(opengd77().detect(&fixture()), Detection::No);
    assert_eq!(driver().detect(&opengd77_fixture()), Detection::No);
    assert_eq!(opengd77().detect(&opengd77_fixture()), Detection::Certain);

    // ops::detect lists only this driver for the fixture.
    let found = ops::detect(&fixture());
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].driver, "ailunce_hd1");
    assert_eq!(found[0].detection, Detection::Certain);
    let found = ops::detect(&opengd77_fixture());
    assert!(found.iter().all(|f| f.driver != "ailunce_hd1"), "{found:?}");

    let mut priority_only = FileSet::new();
    priority_only.put("Channels.csv", b"x\n".to_vec());
    priority_only.put("PriorityContacts.csv", b"x\n".to_vec());
    assert_eq!(driver().detect(&priority_only), Detection::Likely);

    let mut alias_only = FileSet::new();
    alias_only.put("Channels.csv", b"No.,Channel Alias\n".to_vec());
    assert_eq!(driver().detect(&alias_only), Detection::Possible);

    let mut other = FileSet::new();
    other.put("Channels.csv", b"No.,Channel Name\n".to_vec());
    assert_eq!(driver().detect(&other), Detection::No);
    assert_eq!(driver().detect(&FileSet::new()), Detection::No);
}

// --- parsing the fixture ---------------------------------------------------------------------

#[test]
fn parses_fixture_counts_and_keeps_the_vfo_rows() {
    let (codeplug, diags) = parse_ok(&fixture());
    assert_eq!(codeplug.source.as_deref(), Some("ailunce_hd1"));
    // 3000 rows, of which 20 are channels (the VFOs and 2980 empty rows are not).
    assert_eq!(codeplug.channels.len(), 20);
    assert_eq!(codeplug.talkgroups.len(), 7);
    assert_eq!(codeplug.talkgroup_lists.len(), 2);
    assert!(codeplug.zones.is_empty() && codeplug.scan_lists.is_empty());
    assert!(codeplug.radio_ids.is_empty());

    let kept = &codeplug.extras["ailunce_hd1"];
    assert_eq!(kept["VFO-A"], fixture_line(1));
    assert_eq!(kept["VFO-B"], fixture_line(2));
    assert!(
        !kept.contains_key("Contacts.csv"),
        "the address book is empty"
    );

    // Low/Mid power and the missing DMR ID numbers are reported; nothing is an error.
    assert_eq!(diags.count(Severity::Error), 0, "{diags:?}");
    let power = by_code(&diags, Code::UnsupportedFeature);
    assert!(
        power
            .iter()
            .any(|d| d.message.contains("6 channel(s) use Low or Mid"))
    );
    assert!(power.iter().any(|d| d.message.contains("DMR ID")));
}

#[test]
fn parses_fixture_priority_contacts() {
    let (codeplug, _) = parse_ok(&fixture());
    let tg: Vec<(&str, u32, CallType)> = codeplug
        .talkgroups
        .iter()
        .map(|t| (t.name.as_str(), t.number.value(), t.call_type))
        .collect();
    assert_eq!(
        tg,
        [
            ("ALLCALL", 16_777_215, CallType::AllCall),
            ("PRICALL", 12_345_678, CallType::Private),
            ("LOCAL 2", 2, CallType::Group),
            ("LOCAL 9", 9, CallType::Group),
            ("BM Global", 93, CallType::Group),
            ("BM Disconnect", 4000, CallType::Group),
            ("BM US TAC 310", 310, CallType::Group),
        ]
    );
    assert!(codeplug.talkgroups.iter().all(|t| t.extras.is_empty()));
}

#[test]
fn parses_fixture_analog_channels_field_by_field() {
    let (codeplug, _) = parse_ok(&fixture());

    let simplex = channel(&codeplug, "VHF Simplex");
    assert_eq!(simplex.rx_frequency, mhz("146.52"));
    assert_eq!(simplex.tx_frequency, mhz("146.52"));
    assert_eq!(fm(simplex).bandwidth, FmSettings::WIDE);
    assert_eq!(simplex.tx_timeout, Timeout::Seconds(75));
    assert_eq!(simplex.power, Power::Default);
    assert_eq!(simplex.tx_permit, TxPermit::Always);
    assert!(!simplex.rx_only && !simplex.scan.skip_all);
    // The analog channel's default contact (ALLCALL) and radio-1 are CPS defaults, not extras.
    assert!(simplex.extras.is_empty(), "{:?}", simplex.extras);

    // Split, narrow, low power (the level has no wattage, so it is an extra).
    let low = channel(&codeplug, "VHF Low");
    assert_eq!(low.tx_frequency, mhz("144.515"));
    assert_eq!(low.power, Power::Default);
    assert_eq!(extra(low, "Tx Power"), Some("Low"));
    assert_eq!(
        fm(channel(&codeplug, "VHF Narrow")).bandwidth,
        FmSettings::NARROW
    );
    assert_eq!(
        fm(channel(&codeplug, "FRS 01")).bandwidth,
        FmSettings::NARROW
    );

    // Tones: the first tone column (Dec) is what is required to receive.
    let tones = |name: &str| {
        let f = fm(channel(&codeplug, name));
        (f.rx_tone, f.tx_tone)
    };
    assert_eq!(tones("VHF - > T"), (None, ctcss("62.5")));
    assert_eq!(tones("VHF T > -"), (ctcss("254.1"), None));
    assert_eq!(tones("VHF T > T"), (ctcss("77.0"), ctcss("123.0")));
    assert_eq!(tones("VHF - > D"), (None, dcs("D023N")));
    assert_eq!(tones("VHF D > -"), (dcs("D754I"), None));
    assert_eq!(tones("VHF D > D"), (dcs("D754N"), dcs("D023I")));
    assert_eq!(tones("VHF T > D"), (ctcss("62.5"), dcs("D754I")));
    assert_eq!(tones("VHF D > T"), (dcs("D122I"), ctcss("189.9")));

    // TX authority.
    let rx_only = channel(&codeplug, "VHF RX Only---");
    assert!(rx_only.rx_only);
    assert_eq!(rx_only.tx_frequency, mhz("144.515"));
    let free = channel(&codeplug, "VHF CFree");
    assert_eq!(free.tx_permit, TxPermit::ChannelFree);
    assert!(!free.rx_only);
    // "Scan Add/Step" of "No": left out of scanning.
    assert!(free.scan.skip_all);
}

#[test]
fn parses_fixture_digital_channels_field_by_field() {
    let (codeplug, _) = parse_ok(&fixture());
    let tg_id = |name: &str| {
        codeplug
            .talkgroups
            .iter()
            .find(|t| t.name == name)
            .unwrap()
            .id
            .clone()
    };

    let c0s1 = channel(&codeplug, "UHF Digi C0S1");
    let d = dmr(c0s1);
    assert_eq!(d.timeslot, Timeslot::One);
    assert_eq!(d.color_code.value(), 0);
    assert_eq!(d.talkgroup, Some(tg_id("BM Global")));
    assert_eq!(c0s1.tx_permit, TxPermit::Always);
    assert_eq!(c0s1.rx_frequency, mhz("438.9"));
    assert_eq!(c0s1.tx_frequency, mhz("433.9"));
    // The group list is in the row: three members, in order.
    let list = codeplug
        .talkgroup_lists
        .iter()
        .find(|l| Some(&l.id) == d.talkgroup_list.as_ref())
        .unwrap();
    assert_eq!(
        list.talkgroups,
        [
            tg_id("BM Global"),
            tg_id("BM Disconnect"),
            tg_id("BM US TAC 310")
        ]
    );
    assert_eq!(list.name, "Rx List 1");
    assert!(c0s1.extras.is_empty(), "{:?}", c0s1.extras);

    let cc = channel(&codeplug, "UHF CCFree");
    assert_eq!(dmr(cc).timeslot, Timeslot::Two);
    assert_eq!(dmr(cc).color_code.value(), 15);
    assert_eq!(dmr(cc).talkgroup_list, None);
    assert_eq!(cc.tx_permit, TxPermit::SameColorCode);

    // Two channels with the same members share one list.
    let cfree = channel(&codeplug, "UHF CFree");
    let tot = channel(&codeplug, "UHF TOTInf");
    assert_eq!(dmr(cfree).talkgroup_list, dmr(tot).talkgroup_list);
    assert!(dmr(cfree).talkgroup_list.is_some());
    assert_eq!(cfree.tx_permit, TxPermit::ChannelFree);
    assert_eq!(cfree.power, Power::Default);
    assert_eq!(extra(cfree, "Tx Power"), Some("Low"));
    assert_eq!(extra(cfree, "ID Setting"), Some("radio-2"));
    assert!(dmr(cfree).radio_id.is_none());
    assert_eq!(tot.tx_timeout, Timeout::Off);
    assert_eq!(extra(tot, "Tx Power"), Some("Mid"));
}

// --- round trips ---------------------------------------------------------------------------

#[test]
fn same_driver_round_trip_reproduces_the_fixture() {
    let (codeplug, _) = parse_ok(&fixture());
    let (files, diags) = generate(&codeplug);
    assert!(diags.is_empty(), "{diags:?}");
    for name in FILES {
        let generated = file_text(&files, name);
        assert!(generated.contains("\r\n"), "{name} should use CRLF");
        assert!(!without_cr(&generated).contains('\r'));
        assert_eq!(without_cr(&generated), fixture_text(name), "{name}");
    }
    // The CPS exports all 3000 rows: header + 2 VFO + 3000.
    assert_eq!(file_text(&files, "Channels.csv").lines().count(), 3003);
}

#[test]
fn parse_generate_parse_gives_the_same_codeplug() {
    let (first, _) = parse_ok(&fixture());
    let (files, _) = generate(&first);
    let (second, _) = parse_ok(&files);
    assert_eq!(first, second);
}

#[test]
fn json_round_trip_generates_the_same_files() {
    let (codeplug, _) = parse_ok(&fixture());
    let bytes = json::write(&codeplug).unwrap();
    let mut diags = Diagnostics::new();
    let back = json::read("codeplug.json", &bytes, &mut diags).unwrap();
    assert_eq!(back, codeplug);
    let (direct, _) = generate(&codeplug);
    let (via_json, _) = generate(&back);
    for name in FILES {
        assert_eq!(
            file_text(&direct, name),
            file_text(&via_json, name),
            "{name}"
        );
    }
}

#[test]
fn unmodeled_columns_and_address_book_survive_a_round_trip() {
    let odd = row(
        false,
        &[
            ("Channel Alias", "Odd"),
            ("VOX", "Yes"),
            ("Encryption Key", "7"),
            ("GPS", "Yes"),
            ("Slot", "Slot2"),
            ("Contacts", "None"),
            ("Tx Authority 2", "Channel free"),
        ],
    );
    let digital = row(
        true,
        &[
            ("No.", "2"),
            ("Channel Alias", "DOdd"),
            ("Band Width", "12.5K"),
            ("Dec QT/DQT", "62.5"),
            ("Work Mode", "Simplex"),
            ("Relay", "Yes"),
        ],
    );
    let contacts = "Call Type,Contacts Alias,City,Province,Country,Call ID,\n\
                    Private Call,Alice,Denver,CO,US,3100001,\n";
    let priority = fixture_text("PriorityContacts.csv").replace(
        "5,Group Call,BM Global,,,,93,",
        "5,Group Call,BM Global,Wide,Area,Earth,93,",
    );
    let channels = channels_csv(&[odd, digital]);
    let files = fixture_with(&[
        ("Channels.csv", &channels),
        ("Contacts.csv", contacts),
        ("PriorityContacts.csv", &priority),
    ]);
    let (codeplug, _) = parse_ok(&files);
    let odd = channel(&codeplug, "Odd");
    assert_eq!(extra(odd, "VOX"), Some("Yes"));
    assert_eq!(extra(odd, "Contacts"), Some("None"));
    assert_eq!(extra(odd, "Tx Authority (DMR)"), Some("Channel free"));
    let global = codeplug
        .talkgroups
        .iter()
        .find(|t| t.name == "BM Global")
        .unwrap();
    assert_eq!(global.extras["ailunce_hd1"]["City"], "Wide");
    assert_eq!(
        codeplug.extras["ailunce_hd1"]["Contacts.csv"],
        "Private Call,Alice,Denver,CO,US,3100001,"
    );

    let (out, diags) = generate(&codeplug);
    assert!(diags.is_empty(), "{diags:?}");
    assert_eq!(without_cr(&file_text(&out, "Contacts.csv")), contacts);
    assert_eq!(
        without_cr(&file_text(&out, "PriorityContacts.csv")),
        priority
    );
    // Rows after the two channels are the 2998 empty rows the CPS pads with.
    let generated = without_cr(&file_text(&out, "Channels.csv"));
    let made: Vec<&str> = generated.lines().collect();
    let given: Vec<&str> = channels.lines().collect();
    assert_eq!(made.len(), 3003);
    assert_eq!(&made[..given.len()], &given[..]);
}

// --- reading problems ------------------------------------------------------------------------

#[test]
fn missing_channels_file_is_fatal_with_export_steps() {
    let mut files = FileSet::new();
    files.put(
        "PriorityContacts.csv",
        fixture_bytes("PriorityContacts.csv"),
    );
    let Err(Fatal(d)) = parse(&files).0 else {
        panic!("expected a fatal error");
    };
    assert_eq!(d.code, Code::MissingFile);
    assert!(d.help.unwrap().contains("PriorityContacts.csv"));
}

#[test]
fn binary_channels_file_is_fatal() {
    let mut files = fixture();
    files.put("Channels.csv", vec![0, 1, 2, 0, 0, 0, 255, 254, 0, 0]);
    assert!(parse(&files).0.is_err());
}

#[test]
fn missing_optional_files_are_reported_but_not_fatal() {
    let mut files = FileSet::new();
    files.put("Channels.csv", fixture_bytes("Channels.csv"));
    let (codeplug, diags) = parse_ok(&files);
    let missing = by_code(&diags, Code::MissingFile);
    assert_eq!(missing.len(), 2);
    assert!(missing.iter().any(|d| d.severity == Severity::Warning));
    // Without priority contacts, channel references cannot be resolved.
    assert!(codeplug.talkgroups.is_empty());
    assert!(!by_code(&diags, Code::UnresolvedReference).is_empty());
    assert_eq!(codeplug.channels.len(), 20);
}

#[test]
fn text_that_is_not_a_channel_list_reports_missing_columns() {
    let mut files = FileSet::new();
    files.put(
        "Channels.csv",
        b"Channel Number,Channel Name\n1,x\n".to_vec(),
    );
    let (codeplug, diags) = parse_ok(&files);
    assert!(codeplug.channels.is_empty());
    assert!(!by_code(&diags, Code::MissingColumn).is_empty());
}

#[test]
fn invalid_frequency_skips_the_row_with_line_and_column() {
    let bad = row(false, &[("Channel Alias", "Bad"), ("Rx Frequency", "abc")]);
    let good = row(false, &[("Channel Alias", "Good")]);
    let (codeplug, diags) = parse_rows(&[bad, good]);
    assert_eq!(codeplug.channels.len(), 1);
    let skipped = by_code(&diags, Code::RecordSkipped);
    assert_eq!(skipped.len(), 1);
    assert_eq!(skipped[0].location.line, Some(4));
    assert_eq!(skipped[0].location.column.as_deref(), Some("Rx Frequency"));
    assert_eq!(skipped[0].location.file.as_deref(), Some("Channels.csv"));
}

#[test]
fn rows_without_name_or_type_are_skipped() {
    let rows = [
        row(false, &[("Channel Alias", "")]),
        row(
            false,
            &[("Channel Alias", "Typeless"), ("Channel Type", "Fax")],
        ),
    ];
    let (codeplug, diags) = parse_rows(&rows);
    assert!(codeplug.channels.is_empty());
    assert_eq!(by_code(&diags, Code::RecordSkipped).len(), 2);
}

#[test]
fn unreadable_values_become_the_safe_reading_and_are_reported() {
    let rows = [row(
        false,
        &[
            ("Channel Alias", "Soft"),
            ("Tx Authority", "Maybe"),
            ("TOT", "soon"),
            ("Band Width", "20K"),
            ("Enc QT/DQT", "99.9x"),
            ("Tx Power", "Huge"),
        ],
    )];
    let (codeplug, diags) = parse_rows(&rows);
    let soft = channel(&codeplug, "Soft");
    // Never transmit on a channel whose permission cannot be read.
    assert!(soft.rx_only);
    assert_eq!(soft.tx_timeout, Timeout::Default);
    assert_eq!(fm(soft).bandwidth, FmSettings::NARROW);
    assert_eq!(fm(soft).tx_tone, None);
    assert_eq!(by_code(&diags, Code::InvalidValue).len(), 5, "{diags:?}");
    assert!(
        by_code(&diags, Code::InvalidValue)
            .iter()
            .all(|d| d.change.is_some())
    );
}

#[test]
fn unknown_references_and_duplicate_aliases_are_reported() {
    let rows = [row(
        true,
        &[
            ("Channel Alias", "Ghosts"),
            ("Contacts", "Priority Contacts: Nobody"),
            ("Group Lists 1", "Priority Contacts: LOCAL 2"),
            ("Group Lists 2", "Priority Contacts: Missing"),
        ],
    )];
    let (codeplug, diags) = parse_rows(&rows);
    let ch = channel(&codeplug, "Ghosts");
    assert_eq!(dmr(ch).talkgroup, None);
    let unresolved = by_code(&diags, Code::UnresolvedReference);
    assert_eq!(unresolved.len(), 2);
    assert_eq!(unresolved[0].location.column.as_deref(), Some("Contacts"));
    // The resolvable members stay in the list: LOCAL 2 and the row's third member.
    assert_eq!(codeplug.talkgroup_lists[0].talkgroups.len(), 2);

    let priority = "No.,Call Type,Contacts Alias,City,Province,Country,Call ID,\n\
                    1,Group Call,Same,,,,1,\n\
                    2,Group Call,Same,,,,2,\n\
                    3,Group Call,None,,,,3,\n\
                    4,Group Call,,,,,4,\n\
                    5,Group Call,BadId,,,,x,\n";
    let (codeplug, diags) = parse_ok(&fixture_with(&[("PriorityContacts.csv", priority)]));
    assert_eq!(codeplug.talkgroups.len(), 3);
    assert_eq!(by_code(&diags, Code::AmbiguousName).len(), 2);
    assert_eq!(by_code(&diags, Code::RecordSkipped).len(), 2);
}

#[test]
fn analog_group_list_and_conflicting_tx_authority_are_reported() {
    let rows = [
        row(
            false,
            &[
                ("Channel Alias", "AnaList"),
                ("Group Lists 1", "Priority Contacts: LOCAL 2"),
            ],
        ),
        row(
            true,
            &[
                ("Channel Alias", "Both"),
                ("Tx Authority", "Channel Free"),
                ("Tx Authority 2", "Color Code"),
            ],
        ),
    ];
    let (codeplug, diags) = parse_rows(&rows);
    let unsupported = by_code(&diags, Code::UnsupportedFeature);
    assert!(
        unsupported
            .iter()
            .any(|d| d.message.contains("analog channel has an RX group list"))
    );
    assert!(unsupported.iter().any(|d| d.message.contains("both")));
    assert_eq!(
        channel(&codeplug, "Both").tx_permit,
        TxPermit::SameColorCode
    );
}

#[test]
fn header_with_one_tx_authority_column_and_unknown_columns() {
    // An older CPS without the second "Tx Authority", plus a column plungle does not know.
    let header = fixture_line(0).replacen(",Tx Authority,Kill Code", ",Kill Code", 1) + "Mystery";
    let mut cells: Vec<String> = fixture_line(ANALOG_LINE)
        .split(',')
        .map(str::to_string)
        .collect();
    cells.remove(25);
    let text = format!("{header}\n{}Gadget\n", cells.join(","));
    let (codeplug, diags) = parse_ok(&fixture_with(&[("Channels.csv", &text)]));
    assert_eq!(codeplug.channels.len(), 1);
    assert_eq!(codeplug.channels[0].tx_permit, TxPermit::Always);
    assert!(
        by_code(&diags, Code::UnknownColumn)
            .iter()
            .any(|d| d.message.contains("Mystery"))
    );
}

#[test]
fn short_rows_get_defaults_and_long_rows_are_skipped() {
    let short = "No.,Channel Type,Channel Alias,Rx Frequency,Tx Frequency\n\
                 1,Analog CH,Short,146.52000,146.52000\n";
    let (codeplug, diags) = parse_ok(&fixture_with(&[("Channels.csv", short)]));
    assert_eq!(codeplug.channels.len(), 1);
    assert_eq!(codeplug.channels[0].tx_timeout, Timeout::Default);
    assert!(
        by_code(&diags, Code::MissingColumn)
            .iter()
            .all(|d| d.severity == Severity::Info)
    );

    let long = format!(
        "{}\n{},surplus\n",
        fixture_line(0),
        fixture_line(ANALOG_LINE)
    );
    let (codeplug, diags) = parse_ok(&fixture_with(&[("Channels.csv", &long)]));
    assert!(codeplug.channels.is_empty());
    assert_eq!(by_code(&diags, Code::CsvMalformed).len(), 1);
}

#[test]
fn windows_1252_names_are_decoded_and_utf8_is_read_as_utf8() {
    let text = channels_csv(&[row(false, &[("Channel Alias", "Caf\u{e9}")])]);
    let (codeplug, _) = parse_ok(&fixture_with(&[("Channels.csv", &text)]));
    assert_eq!(codeplug.channels[0].name, "Caf\u{e9}");
    // The same file as Windows-1252 bytes (the rest is ASCII).
    let bytes: Vec<u8> = text
        .chars()
        .map(|c| if c == '\u{e9}' { 0xE9 } else { c as u8 })
        .collect();
    let mut files = fixture();
    files.put("Channels.csv", bytes);
    let (codeplug, _) = parse_ok(&files);
    assert_eq!(codeplug.channels[0].name, "Caf\u{e9}");
    // Writing a name Windows-1252 cannot hold replaces it and says so.
    let (out, diags) = generate(&codeplug_with(vec![fm_channel(
        "c",
        "\u{3a9}mega",
        "146.52",
    )]));
    assert_eq!(by_code(&diags, Code::EncodeReplaced).len(), 1);
    assert!(file_text(&out, "Channels.csv").is_ascii());
}

#[test]
fn truncated_and_corrupted_files_never_panic() {
    // The first 6 KB of Channels.csv (header, VFOs, all 20 channels) keep this test quick; the
    // other 2980 rows are empty.
    let mut original = fixture();
    original.put(
        "Channels.csv",
        fixture_bytes("Channels.csv")[..6000].to_vec(),
    );
    for name in FILES {
        let bytes = original.get(name).unwrap().bytes.clone();
        for length in (0..=bytes.len()).filter(|n| n % 97 == 0 || *n + 3 >= bytes.len()) {
            let mut files = original.clone();
            files.put(name, bytes[..length].to_vec());
            if let (Ok(codeplug), _) = parse(&files) {
                let (generated, _) = generate(&codeplug);
                assert_eq!(generated.len(), 3);
            }
        }
        for replacement in [b'"', b';', 0xFF, b'\n', b','] {
            for position in (0..bytes.len()).step_by(37) {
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
    empty.put("Channels.csv", Vec::new());
    let (result, diags) = parse(&empty);
    assert!(
        result.is_ok(),
        "an empty Channels.csv gives no channels, not a crash"
    );
    assert!(!by_code(&diags, Code::CsvMalformed).is_empty());
}

// --- generating --------------------------------------------------------------------------------

#[test]
fn empty_codeplug_writes_all_three_files_with_default_vfo_rows() {
    let (files, diags) = generate(&Codeplug::default());
    assert!(diags.is_empty(), "{diags:?}");
    assert_eq!(files.len(), 3);
    let channels = without_cr(&file_text(&files, "Channels.csv"));
    let lines: Vec<&str> = channels.lines().collect();
    assert_eq!(lines.len(), 3003);
    assert_eq!(lines[0], fixture_line(0));
    // Without VFO rows to keep, the CPS's own default rows are written.
    assert_eq!(lines[1], fixture_line(1));
    assert_eq!(lines[2], fixture_line(2));
    assert!(lines[3..].iter().all(|l| *l == ",".repeat(68)));
    assert_eq!(
        without_cr(&file_text(&files, "Contacts.csv")),
        "Call Type,Contacts Alias,City,Province,Country,Call ID,\n"
    );
    assert_eq!(
        without_cr(&file_text(&files, "PriorityContacts.csv")),
        "No.,Call Type,Contacts Alias,City,Province,Country,Call ID,\n"
    );
}

#[test]
fn fm_channel_row_has_the_cps_defaults() {
    let mut ch = fm_channel("c", "Simplex", "146.52");
    ch.tx_timeout = Timeout::Seconds(75);
    ch.scan.skip_all = true;
    let (files, diags) = generate(&codeplug_with(vec![ch]));
    assert!(diags.is_empty(), "{diags:?}");
    let cells = channel_rows(&files).remove(0);
    let mut expected: Vec<String> = fixture_line(ANALOG_LINE)
        .split(',')
        .map(str::to_string)
        .collect();
    expected[2] = "Simplex".into();
    expected[9] = "No".into(); // Scan Add
    expected[28] = "None".into(); // no all call in this codeplug: no contact
    assert_eq!(cells, expected);
}

#[test]
fn dmr_channel_writes_contact_group_list_slot_and_color_code() {
    let mut ch = dmr_channel("d", "Digi", "438.9");
    ch.tx_frequency = mhz("433.9");
    ch.tx_permit = TxPermit::SameColorCode;
    if let Mode::Dmr(d) = &mut ch.mode {
        d.timeslot = Timeslot::Two;
        d.color_code = ColorCode::new(7).unwrap();
        d.talkgroup = Some(Id::new("tg1"));
        d.talkgroup_list = Some(Id::new("list"));
    }
    let mut codeplug = codeplug_with(vec![ch]);
    codeplug.talkgroups = vec![
        talkgroup("all", "All", 16_777_215, CallType::AllCall),
        talkgroup("tg1", "TG 1", 1, CallType::Group),
        talkgroup("tg2", "TG 2", 2, CallType::Group),
    ];
    codeplug.talkgroup_lists = vec![TalkgroupList {
        id: Id::new("list"),
        name: "Anything".into(),
        talkgroups: vec![Id::new("tg2"), Id::new("tg1")],
        provenance: None,
        extras: Extras::new(),
    }];
    let (files, diags) = generate(&codeplug);
    assert!(diags.is_empty(), "{diags:?}");
    let cells = channel_rows(&files).remove(0);
    assert_eq!(cells[1], "Digital CH");
    assert_eq!(cells[3], "438.90000");
    assert_eq!(cells[4], "433.90000");
    assert_eq!(&cells[15], "Allow TX");
    assert_eq!(&cells[25], "Color Code");
    assert_eq!(&cells[18], "Slot2");
    assert_eq!(&cells[20], "7");
    assert_eq!(&cells[28], "Priority Contacts: TG 1");
    assert_eq!(&cells[30], "Priority Contacts: TG 2");
    assert_eq!(&cells[31], "Priority Contacts: TG 1");
    assert_eq!(&cells[32], "");
    let priority = without_cr(&file_text(&files, "PriorityContacts.csv"));
    assert!(priority.contains("\n1,All Call,All,,,,,\n2,Group Call,TG 1,,,,1,\n"));
    // An analog channel in the same codeplug points at the all call.
    codeplug.channels.push(fm_channel("a", "Analog", "146.52"));
    let (files, _) = generate(&codeplug);
    assert_eq!(&channel_rows(&files)[1][28], "Priority Contacts: All");
}

#[test]
fn too_many_channels_keeps_the_first_3000_and_names_the_rest() {
    let channels: Vec<Channel> = (0..3010)
        .map(|i| fm_channel(&format!("c{i}"), &format!("Ch {i}"), "146.52"))
        .collect();
    let (files, diags) = generate(&codeplug_with(channels));
    let dropped = by_code(&diags, Code::ItemDropped);
    assert_eq!(dropped.len(), 1);
    assert!(dropped[0].message.contains("3000") && dropped[0].message.contains("Ch 3000"));
    assert!(dropped[0].message.contains("last 10"));
    let text = file_text(&files, "Channels.csv");
    assert_eq!(
        text.lines().count(),
        3003,
        "the CPS file always has 3000 rows"
    );
    assert!(text.contains("\r\n2999,"));
    assert!(!text.contains("Ch 3000"));
}

#[test]
fn am_channels_long_names_and_unsafe_names_are_reported() {
    let mut am = fm_channel("am", "Airband", "121.5");
    am.mode = Mode::Am(Default::default());
    let long = fm_channel("long", "Fifteen Chars!!", "146.52");
    let comma = fm_channel("comma", "Net, \"A\"", "146.54");
    let mut codeplug = codeplug_with(vec![am, long, comma]);
    codeplug.talkgroups = vec![
        talkgroup("t1", "TGIF AsiaPacific", 112, CallType::Group),
        talkgroup("t2", "tgif asiapacifi", 113, CallType::Group),
        talkgroup("t3", "None", 114, CallType::Group),
        talkgroup("t4", "", 115, CallType::Group),
    ];
    let (files, diags) = generate(&codeplug);

    let dropped = by_code(&diags, Code::ItemDropped);
    assert_eq!(dropped.len(), 1);
    assert!(dropped[0].message.contains("Airband"));

    let truncated = by_code(&diags, Code::NameTruncated);
    assert!(truncated.iter().any(|d| {
        let c = d.change.as_ref().unwrap();
        c.before == "Fifteen Chars!!" && c.after == "Fifteen Chars!"
    }));
    // Commas and quotes cannot be in a CPS name (it never quotes), so they become spaces.
    let renamed = by_code(&diags, Code::NameRenamed);
    assert!(
        renamed
            .iter()
            .any(|d| d.change.as_ref().unwrap().after == "Net   A "),
        "{renamed:?}"
    );
    let rows = channel_rows(&files);
    assert_eq!(rows.len(), 3000);
    assert_eq!(rows[0][2], "Fifteen Chars!");
    assert_eq!(rows[1][2], "Net   A ");
    assert_eq!(rows[2][2], "");

    // Contact aliases are references, so they must be unique, not "None", and not empty.
    let priority = without_cr(&file_text(&files, "PriorityContacts.csv"));
    let names: Vec<&str> = priority
        .lines()
        .skip(1)
        .map(|l| l.split(',').nth(2).unwrap())
        .collect();
    assert_eq!(
        names,
        ["TGIF AsiaPacif", "tgif asiapac 2", "None 2", "talkgroup 4"]
    );
}

#[test]
fn zones_scan_lists_radio_ids_and_unused_lists_are_reported_as_information() {
    let mut codeplug = codeplug_with(vec![fm_channel("a", "A", "146.52")]);
    codeplug.zones.push(Zone {
        id: Id::new("z"),
        name: "Zone".into(),
        channels: vec![Id::new("a")],
        provenance: None,
        extras: Extras::new(),
    });
    codeplug.scan_lists.push(ScanList {
        id: Id::new("s"),
        name: "Scan".into(),
        channels: vec![Id::new("a")],
        provenance: None,
        extras: Extras::new(),
    });
    codeplug.channels[0].scan.scan_list = Some(Id::new("s"));
    codeplug.radio_ids.push(RadioId {
        id: Id::new("r"),
        name: "Me".into(),
        number: DmrNumber::new(3_100_000).unwrap(),
        provenance: None,
        extras: Extras::new(),
    });
    codeplug.talkgroup_lists.push(TalkgroupList {
        id: Id::new("l"),
        name: "Unused".into(),
        talkgroups: Vec::new(),
        provenance: None,
        extras: Extras::new(),
    });
    let (_, diags) = generate(&codeplug);
    let not_written = by_code(&diags, Code::DataNotWritten);
    assert_eq!(not_written.len(), 4, "{not_written:?}");
    assert!(not_written.iter().all(|d| d.severity == Severity::Info));
    for word in ["zones", "scan lists", "DMR ID numbers", "talkgroup lists"] {
        assert!(
            not_written.iter().any(|d| d.message.contains(word)),
            "{word}"
        );
    }
}

#[test]
fn values_that_cannot_be_written_exactly_are_changed_and_reported() {
    let mut a = fm_channel("a", "Precise", "146.520005");
    a.tx_timeout = Timeout::Seconds(100);
    a.power = Power::watts(5);
    if let Mode::Fm(f) = &mut a.mode {
        f.bandwidth = Frequency::from_khz(20);
        f.rx_tone = ctcss("100.5");
        f.tx_tone = ctcss("100.0");
    }
    let mut b = fm_channel("b", "Different", "146.54");
    b.tx_permit = TxPermit::DifferentTone;
    b.power = Power::watts(3);
    b.tx_timeout = Timeout::Seconds(5);
    let mut c = dmr_channel("c", "DiffCC", "438.9");
    c.tx_permit = TxPermit::DifferentColorCode;
    c.tx_timeout = Timeout::Seconds(900);
    c.power = Power::Milliwatts(100);
    let mut d = fm_channel("d", "NoTimeout", "146.56");
    d.tx_timeout = Timeout::Default;
    d.power = Power::Milliwatts(10_000);
    let (files, diags) = generate(&codeplug_with(vec![a, b, c, d]));
    let rows = channel_rows(&files);

    // Frequency rounded to 10 Hz, timeout down to a step, VHF 5 W is the Mid level.
    assert_eq!(rows[0][3], "146.52001");
    assert_eq!(rows[0][6], "90S");
    assert_eq!(rows[0][5], "Mid");
    assert_eq!(rows[0][12], "12.5K");
    assert_eq!(rows[0][13], "None"); // 100.5 Hz is not in the CPS list
    assert_eq!(rows[0][14], "100.0");
    // 3 W is below Mid: Low. Timeout under 15 s becomes 15 s, never "Endless".
    assert_eq!(rows[1][5], "Low");
    assert_eq!(rows[1][6], "15S");
    assert_eq!(rows[1][15], "Channel Free");
    // 0.1 W is below the lowest level: Low, reported as more than requested. 900 s caps at 600.
    assert_eq!(rows[2][5], "Low");
    assert_eq!(rows[2][6], "600S");
    assert_eq!(rows[2][25], "Channel free");
    assert_eq!(rows[3][5], "High");
    assert_eq!(rows[3][6], "75S");

    let changed = by_code(&diags, Code::ValueChanged);
    let about = |needle: &str| {
        changed
            .iter()
            .filter(|d| d.message.contains(needle))
            .count()
    };
    assert_eq!(about("more precision"), 2); // receive and transmit
    assert_eq!(about("timeout"), 3, "{changed:?}");
    assert_eq!(about("not an Ailunce HD1 level"), 1);
    assert_eq!(about("below the lowest"), 1);
    assert_eq!(about("12.5K and 25K"), 1);
    assert_eq!(about("tone"), 1);
    assert_eq!(about("no such TX permit"), 2);
    assert!(changed.iter().all(|d| d.change.is_some()));
    let defaults = by_code(&diags, Code::DefaultApplied);
    assert_eq!(defaults.len(), 1);
    assert!(defaults[0].message.contains("1 channel"));
}

#[test]
fn rx_only_channels_and_scan_flags_are_written() {
    let mut a = fm_channel("a", "Listen", "146.52");
    a.rx_only = true;
    a.tx_permit = TxPermit::ChannelFree;
    let mut b = fm_channel("b", "ZoneSkip", "146.54");
    b.scan.skip_zone = true;
    let (files, diags) = generate(&codeplug_with(vec![a, b]));
    assert!(diags.is_empty(), "{diags:?}");
    let rows = channel_rows(&files);
    assert_eq!(rows[0][15], "Prohibit TX");
    assert_eq!(rows[1][9], "No");
}

#[test]
fn power_extras_are_used_for_default_power_and_ignored_for_explicit_power() {
    let mut a = fm_channel("a", "Kept", "146.52");
    a.extras.insert(
        "ailunce_hd1".into(),
        [("Tx Power".to_string(), "Low".to_string())].into(),
    );
    let mut b = a.clone();
    b.id = Id::new("b");
    b.name = "Explicit".into();
    b.power = Power::watts(10);
    let (files, _) = generate(&codeplug_with(vec![a, b]));
    let rows = channel_rows(&files);
    assert_eq!(rows[0][5], "Low");
    assert_eq!(rows[1][5], "High");
}

#[test]
fn over_long_group_lists_and_dangling_references_are_reported() {
    let mut ch = dmr_channel("d", "Digi", "438.9");
    if let Mode::Dmr(d) = &mut ch.mode {
        d.talkgroup = Some(Id::new("ghost"));
        d.talkgroup_list = Some(Id::new("big"));
    }
    let mut codeplug = codeplug_with(vec![ch]);
    let members: Vec<Id> = (0..35).map(|i| Id::new(format!("t{i}"))).collect();
    codeplug.talkgroups = (0..35)
        .map(|i| talkgroup(&format!("t{i}"), &format!("TG {i}"), i + 1, CallType::Group))
        .collect();
    codeplug.talkgroup_lists = vec![TalkgroupList {
        id: Id::new("big"),
        name: "Big".into(),
        talkgroups: members,
        provenance: None,
        extras: Extras::new(),
    }];
    let (files, diags) = generate(&codeplug);
    let dropped = by_code(&diags, Code::ReferenceDropped);
    assert_eq!(dropped.len(), 2, "{dropped:?}");
    assert!(dropped.iter().any(|d| d.message.contains("ghost")));
    assert!(dropped.iter().any(|d| d.message.contains("last 2")));
    let cells = channel_rows(&files).remove(0);
    assert_eq!(cells[28], "None");
    assert_eq!(cells[62], "Priority Contacts: TG 32");
    assert_eq!(cells[63], "No"); // the GPS column that follows the 33 list columns
}

// --- other drivers -----------------------------------------------------------------------------

#[test]
fn opengd77_fixture_converts_to_the_hd1_and_back_keeping_the_channels() {
    let mut diags = Diagnostics::new();
    let source = opengd77()
        .parse(&opengd77_fixture(), &ParseOptions::default(), &mut diags)
        .unwrap();
    let (files, diags) = generate(&source);
    assert_eq!(by_code(&diags, Code::ItemDropped).len(), 0, "{diags:?}");
    // Zones, which the HD1 CSV cannot hold, are reported as information.
    assert!(
        by_code(&diags, Code::DataNotWritten)
            .iter()
            .any(|d| d.message.contains("zones"))
    );
    // The 0.5 W and 0.05 W channels are placed on the Low level, with a warning each.
    assert!(
        by_code(&diags, Code::ValueChanged)
            .iter()
            .any(|d| d.message.contains("below the lowest"))
    );

    let (back, _) = parse_ok(&files);
    assert_eq!(back.channels.len(), source.channels.len());
    for (a, b) in source.channels.iter().zip(&back.channels) {
        assert_eq!(a.name.chars().take(14).collect::<String>(), b.name);
        assert_eq!(a.rx_frequency, b.rx_frequency);
        assert_eq!(a.tx_frequency, b.tx_frequency);
        assert_eq!(a.mode.kind(), b.mode.kind());
        assert_eq!(a.rx_only, b.rx_only);
    }
    assert_eq!(back.talkgroups.len(), source.talkgroups.len());
    // Contact references survive the trip by name.
    let digital = |cp: &Codeplug| {
        cp.channels
            .iter()
            .filter_map(|c| match &c.mode {
                Mode::Dmr(d) => d
                    .talkgroup
                    .as_ref()
                    .map(|t| cp.talkgroup(t).unwrap().number),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(digital(&source), digital(&back));
    // The fixture's DMR channels have lists; they come back as per-channel lists.
    assert!(!back.talkgroup_lists.is_empty());
}

#[test]
fn hd1_fixture_converts_to_opengd77_and_back_keeping_the_channels() {
    let (source, _) = parse_ok(&fixture());
    let mut diags = Diagnostics::new();
    let out = opengd77()
        .generate(&source, &GenerateOptions::default(), &mut diags)
        .unwrap();
    // The permits OpenGD77 cannot hold are reported, never silently dropped.
    assert_eq!(
        by_code(&diags, Code::ValueChanged)
            .iter()
            .filter(|d| d.message.contains("TX permit"))
            .count(),
        3
    );
    let mut diags = Diagnostics::new();
    let via = opengd77()
        .parse(&out, &ParseOptions::default(), &mut diags)
        .unwrap();
    let (files, _) = generate(&via);
    let (back, _) = parse_ok(&files);
    assert_eq!(back.channels.len(), source.channels.len());
    for (a, b) in source.channels.iter().zip(&back.channels) {
        assert_eq!(a.name, b.name);
        assert_eq!(
            (a.rx_frequency, a.tx_frequency),
            (b.rx_frequency, b.tx_frequency)
        );
        assert_eq!(a.rx_only, b.rx_only);
        assert_eq!(a.mode.kind(), b.mode.kind());
        if let (Mode::Fm(x), Mode::Fm(y)) = (&a.mode, &b.mode) {
            assert_eq!(
                (x.bandwidth, x.rx_tone, x.tx_tone),
                (y.bandwidth, y.rx_tone, y.tx_tone)
            );
        }
    }
    assert_eq!(back.talkgroups.len(), 7);
}

#[test]
fn import_through_ops_uses_the_driver() {
    let options = ImportOptions {
        format: None,
        encoding: None,
    };
    let outcome = ops::import(&fixture(), &options, &Bandplan::default_us());
    let imported = outcome.value.expect("imports");
    assert_eq!(imported.format, "ailunce_hd1");
    assert_eq!(imported.counts.channels, 20);
    assert_eq!(imported.counts.talkgroups, 7);
}

#[test]
fn color_code_permit_on_an_fm_channel_is_not_written_as_always() {
    let mut a = fm_channel("a", "FmColor", "146.52");
    a.tx_permit = TxPermit::SameColorCode;
    let (files, diags) = generate(&codeplug_with(vec![a]));
    let rows = channel_rows(&files);
    assert_eq!(rows[0][15], "Channel Free");
    assert!(
        diags
            .iter()
            .any(|d| d.code == Code::ValueChanged && d.message.contains("color-code TX rule")),
        "a more restrictive permit must be reported"
    );
}
