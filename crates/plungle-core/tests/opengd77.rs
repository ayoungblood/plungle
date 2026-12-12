//! Tests of the OpenGD77 CPS driver (`opengd77_rt3s`) against the real export in
//! `fixtures/opengd77_rt3s/basic/` and against hand-made broken input.

// Integration tests are outside `cfg(test)`, so clippy.toml's allowances do not apply.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::collections::BTreeMap;

use plungle_core::diagnostics::{Code, Diagnostic, Diagnostics, Fatal, Severity};
use plungle_core::drivers::{self, Detection, Driver, GenerateOptions, ParseOptions};
use plungle_core::json;
use plungle_core::model::{
    CallType, Channel, ChannelScan, Codeplug, DmrSettings, Extras, FmSettings, Id, Mode, Talkgroup,
    TalkgroupList, Zone,
};
use plungle_core::package::FileSet;
use plungle_core::values::{
    ColorCode, CtcssTone, DcsCode, DcsPolarity, DmrNumber, Frequency, Power, Squelch, Timeout,
    Timeslot, Tone,
};

const FIXTURE_DIR: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/opengd77_rt3s/basic"
);
const FILES: [&str; 6] = [
    "Channels.csv",
    "Contacts.csv",
    "TG_Lists.csv",
    "Zones.csv",
    "APRS.csv",
    "DTMF.csv",
];
const CHANNEL_HEADER: &str = "Channel Number,Channel Name,Channel Type,Rx Frequency,Tx Frequency,Bandwidth (kHz),Colour Code,Timeslot,Contact,TG List,DMR ID,TS1_TA_Tx,TS2_TA_Tx ID,RX Tone,TX Tone,Squelch,Power,Rx Only,Zone Skip,All Skip,TOT,VOX,No Beep,No Eco,APRS,Latitude,Longitude,Use location";

// --- helpers ---------------------------------------------------------------------------------

fn driver() -> &'static dyn Driver {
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

/// One Channels.csv data row, starting from an analog channel with default values and applying
/// `overrides` (column name, cell text).
fn analog_row(overrides: &[(&str, &str)]) -> String {
    let defaults = [
        ("Channel Number", "1"),
        ("Channel Name", "Test"),
        ("Channel Type", "Analogue"),
        ("Rx Frequency", "\t146.52000"),
        ("Tx Frequency", "\t146.52000"),
        ("Bandwidth (kHz)", "25"),
        ("RX Tone", "None"),
        ("TX Tone", "None"),
        ("Squelch", "Disabled"),
        ("Power", "Master"),
        ("Rx Only", "No"),
        ("Zone Skip", "No"),
        ("All Skip", "No"),
        ("TOT", "0"),
        ("VOX", "Off"),
        ("No Beep", "No"),
        ("No Eco", "No"),
        ("APRS", "None"),
        ("Latitude", "0"),
        ("Longitude", "0"),
        ("Use location", "No"),
    ];
    row_from(&defaults, overrides)
}

fn digital_row(overrides: &[(&str, &str)]) -> String {
    let defaults = [
        ("Channel Number", "1"),
        ("Channel Name", "Test DMR"),
        ("Channel Type", "Digital"),
        ("Rx Frequency", "\t438.70000"),
        ("Tx Frequency", "\t433.70000"),
        ("Colour Code", "1"),
        ("Timeslot", "1"),
        ("Contact", "None"),
        ("TG List", "None"),
        ("DMR ID", "None"),
        ("TS1_TA_Tx", "Off"),
        ("TS2_TA_Tx ID", "Off"),
        ("Power", "Master"),
        ("Rx Only", "No"),
        ("Zone Skip", "No"),
        ("All Skip", "No"),
        ("TOT", "0"),
        ("VOX", "Off"),
        ("No Beep", "No"),
        ("No Eco", "No"),
        ("APRS", "None"),
        ("Latitude", "0"),
        ("Longitude", "0"),
        ("Use location", "No"),
    ];
    row_from(&defaults, overrides)
}

fn row_from(defaults: &[(&str, &str)], overrides: &[(&str, &str)]) -> String {
    let mut cells: BTreeMap<&str, &str> = defaults.iter().copied().collect();
    cells.extend(overrides.iter().copied());
    CHANNEL_HEADER
        .split(',')
        .map(|column| *cells.get(column).unwrap_or(&""))
        .collect::<Vec<_>>()
        .join(",")
}

/// A Channels.csv with the standard header and the given rows.
fn channels_csv(rows: &[String]) -> String {
    let mut text = format!("{CHANNEL_HEADER}\n");
    for row in rows {
        text.push_str(row);
        text.push('\n');
    }
    text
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
        tx_permit: Default::default(),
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

// --- registration and detection --------------------------------------------------------------

#[test]
fn driver_is_registered_with_limits_from_the_spec() {
    let info = driver().info();
    assert_eq!(info.id, "opengd77_rt3s");
    assert!(info.can_parse && info.can_generate);
    assert_eq!(info.limits.channels, Some(1024));
    assert_eq!(info.limits.channel_name_len, Some(15));
    assert_eq!(info.limits.talkgroup_name_len, Some(16));
    assert_eq!(info.limits.channels_per_zone, Some(80));
    assert_eq!(info.limits.talkgroups_per_list, Some(32));
    assert_eq!(info.files.len(), 6);
    assert!(info.radios.contains(&"Retevis RT3S"));
}

#[test]
fn detects_the_fixture_and_nothing_else() {
    assert_eq!(driver().detect(&fixture()), Detection::Certain);

    let mut names_only = FileSet::new();
    for name in ["Channels.csv", "Contacts.csv", "Zones.csv"] {
        names_only.put(name, b"x\n".to_vec());
    }
    assert_eq!(driver().detect(&names_only), Detection::Likely);

    let mut other = FileSet::new();
    other.put("Channel.CSV", b"No.,Channel Name\n".to_vec());
    assert_eq!(driver().detect(&other), Detection::No);
    assert_eq!(driver().detect(&FileSet::new()), Detection::No);
}

// --- parsing the fixture ---------------------------------------------------------------------

#[test]
fn parses_fixture_counts_and_references() {
    let (codeplug, diags) = parse_ok(&fixture());
    assert_eq!(codeplug.source.as_deref(), Some("opengd77_rt3s"));
    assert_eq!(codeplug.channels.len(), 18);
    assert_eq!(codeplug.talkgroups.len(), 9);
    assert_eq!(codeplug.talkgroup_lists.len(), 2);
    assert_eq!(codeplug.zones.len(), 3);
    assert!(codeplug.scan_lists.is_empty());
    assert!(codeplug.radio_ids.is_empty());
    assert!(
        codeplug.extras.is_empty(),
        "APRS.csv and DTMF.csv have no rows"
    );

    // The clean fixture produces only the "encoding detected" information, one per file.
    assert_eq!(diags.count(Severity::Error), 0, "{:?}", diags);
    assert_eq!(diags.count(Severity::Warning), 0, "{:?}", diags);
    assert!(diags.iter().all(|d| d.code == Code::EncodingDetected));
    assert_eq!(diags.len(), 6);

    // Zones hold channel ids, in file order.
    let zone = codeplug.zones.iter().find(|z| z.name == "Digital").unwrap();
    let names: Vec<&str> = zone
        .channels
        .iter()
        .map(|id| codeplug.channel(id).unwrap().name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "D Rep C1S1",
            "D Rep C15S2",
            "D Rep Private",
            "D Rep ALLCALL",
            "D Rep BM World"
        ]
    );
    // TG lists hold talkgroup ids.
    let list = &codeplug.talkgroup_lists[0];
    assert_eq!(list.name, "Brandmeister");
    let members: Vec<&str> = list
        .talkgroups
        .iter()
        .map(|id| codeplug.talkgroup(id).unwrap().name.as_str())
        .collect();
    assert_eq!(members, ["BM World", "BM TAC 310", "BM Colorado"]);
}

#[test]
fn parses_fixture_talkgroups() {
    let (codeplug, _) = parse_ok(&fixture());
    let find = |name: &str| codeplug.talkgroups.iter().find(|t| t.name == name).unwrap();
    assert_eq!(find("BM World").number.value(), 91);
    assert_eq!(find("BM World").call_type, CallType::Group);
    assert_eq!(find("ALL CALL").number, DmrNumber::ALL_CALL);
    assert_eq!(find("ALL CALL").call_type, CallType::AllCall);
    assert_eq!(find("Private1234").call_type, CallType::Private);
    assert_eq!(find("Private1234").number.value(), 12_345_678);
    assert_eq!(find("TGIF AsiaPacific").name.len(), 16);
    assert_eq!(find("BM World").id.as_str(), "bm-world");
    let provenance = find("BM World").provenance.as_ref().unwrap();
    assert_eq!(provenance.driver, "opengd77_rt3s");
    assert_eq!(provenance.file, "Contacts.csv");
    assert_eq!(provenance.line, 2);
}

#[test]
fn parses_fixture_fm_channels_field_by_field() {
    let (codeplug, _) = parse_ok(&fixture());

    let simplex = channel(&codeplug, "VHF Simplex");
    assert_eq!(simplex.id.as_str(), "vhf-simplex");
    assert_eq!(simplex.rx_frequency, mhz("146.52"));
    assert_eq!(simplex.tx_frequency, mhz("146.52"));
    assert_eq!(simplex.power, Power::Default);
    assert_eq!(simplex.tx_timeout, Timeout::Off);
    assert!(!simplex.rx_only);
    assert_eq!(fm(simplex).bandwidth, FmSettings::WIDE);
    assert_eq!(fm(simplex).squelch, Squelch::Default);
    assert_eq!(fm(simplex).rx_tone, None);
    let provenance = simplex.provenance.as_ref().unwrap();
    assert_eq!(
        (provenance.file.as_str(), provenance.line),
        ("Channels.csv", 2)
    );

    // CTCSS in both directions, different tones.
    let ctcss_channel = channel(&codeplug, "A Tone C-C");
    assert_eq!(ctcss_channel.rx_frequency, mhz("145.115"));
    assert_eq!(ctcss_channel.tx_frequency, mhz("144.515"));
    assert_eq!(fm(ctcss_channel).rx_tone, ctcss("67.0"));
    assert_eq!(fm(ctcss_channel).tx_tone, ctcss("254.1"));
    assert_eq!(ctcss_channel.tx_timeout, Timeout::Seconds(60));

    // DCS, normal and inverted.
    let dcs_channel = channel(&codeplug, "A Tone D-D");
    assert_eq!(fm(dcs_channel).rx_tone, dcs("D023N"));
    assert_eq!(fm(dcs_channel).tx_tone, dcs("D754I"));
    let Some(Tone::Dcs(inverted)) = fm(dcs_channel).tx_tone else {
        panic!("not DCS")
    };
    assert_eq!(inverted.polarity(), DcsPolarity::Inverted);
    // Mixed kinds.
    assert_eq!(fm(channel(&codeplug, "A Tone C-D")).rx_tone, ctcss("100.0"));
    assert_eq!(fm(channel(&codeplug, "A Tone C-D")).tx_tone, dcs("D754N"));
    assert_eq!(fm(channel(&codeplug, "A Tone D-C")).rx_tone, dcs("D023I"));
    assert_eq!(fm(channel(&codeplug, "A Tone D-C")).tx_tone, ctcss("88.5"));

    // RX only.
    assert!(channel(&codeplug, "UHF RX Only").rx_only);
    // Narrow bandwidth and a power level.
    let frs = channel(&codeplug, "FRS 01");
    assert_eq!(fm(frs).bandwidth, FmSettings::NARROW);
    assert_eq!(frs.power, Power::Milliwatts(500));

    // Squelch values and power levels P5, P7, P1; skip flags.
    let open = channel(&codeplug, "Squelch Open");
    assert_eq!(fm(open).squelch, Squelch::Percent(0));
    assert_eq!(open.power, Power::watts(1));
    let fifteen = channel(&codeplug, "Squelch 15%");
    assert_eq!(fm(fifteen).squelch, Squelch::Percent(15));
    assert_eq!(fifteen.power, Power::watts(3));
    let closed = channel(&codeplug, "Squelch Closed");
    assert_eq!(fm(closed).squelch, Squelch::Percent(100));
    assert_eq!(closed.power, Power::Milliwatts(50));
    assert!(closed.scan.skip_all);
    assert!(!closed.scan.skip_zone);
    assert_eq!(
        fm(channel(&codeplug, "A Tone RX")).squelch,
        Squelch::Percent(5)
    );
    assert_eq!(
        fm(channel(&codeplug, "A Tone TX")).squelch,
        Squelch::Percent(80)
    );
    assert_eq!(fm(channel(&codeplug, "A Tone TX")).rx_tone, None);
    assert_eq!(fm(channel(&codeplug, "A Tone TX")).tx_tone, ctcss("123.0"));
}

#[test]
fn parses_fixture_dmr_channels_field_by_field() {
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
    let list_id = |name: &str| {
        codeplug
            .talkgroup_lists
            .iter()
            .find(|l| l.name == name)
            .unwrap()
            .id
            .clone()
    };

    // A channel with a TG list and no contact.
    let brandmeister = channel(&codeplug, "D Rep C1S1");
    let settings = dmr(brandmeister);
    assert_eq!(brandmeister.rx_frequency, mhz("438.7"));
    assert_eq!(brandmeister.tx_frequency, mhz("433.7"));
    assert_eq!(settings.color_code, ColorCode::new(1).unwrap());
    assert_eq!(settings.timeslot, Timeslot::One);
    assert_eq!(settings.talkgroup, None);
    assert_eq!(settings.talkgroup_list, Some(list_id("Brandmeister")));
    assert_eq!(brandmeister.tx_timeout, Timeout::Seconds(120));
    assert_eq!(brandmeister.power, Power::Default);

    let tgif = channel(&codeplug, "D Rep C15S2");
    assert_eq!(dmr(tgif).color_code.value(), 15);
    assert_eq!(dmr(tgif).timeslot, Timeslot::Two);
    assert_eq!(dmr(tgif).talkgroup_list, Some(list_id("TGIF")));

    // Channels with a contact and no TG list; color code 0.
    let private = channel(&codeplug, "D Rep Private");
    assert_eq!(dmr(private).talkgroup, Some(tg_id("Private1234")));
    assert_eq!(dmr(private).talkgroup_list, None);
    assert_eq!(dmr(private).color_code.value(), 0);
    assert!(private.scan.skip_all && !private.scan.skip_zone);
    let all_call = channel(&codeplug, "D Rep ALLCALL");
    assert_eq!(dmr(all_call).talkgroup, Some(tg_id("ALL CALL")));
    assert!(all_call.scan.skip_zone && all_call.scan.skip_all);
    assert_eq!(dmr(all_call).timeslot, Timeslot::Two);

    // Columns without a model field are not stored while they hold the CPS defaults.
    assert!(brandmeister.extras.is_empty());
}

// --- round trips -----------------------------------------------------------------------------

/// The fixture was normalized to LF by git (see CONTINUITY.md), while the driver writes CRLF, so
/// files are compared with every '\r' removed.
fn without_cr(text: &str) -> String {
    text.replace('\r', "")
}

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
fn unmodeled_columns_survive_a_same_driver_round_trip() {
    let mut row_a = analog_row(&[
        ("Channel Name", "Odd Analog"),
        ("Power", "-W+"),
        ("VOX", "On"),
        ("No Beep", "Yes"),
        ("Latitude", "39.5"),
        ("Longitude", "-105.25"),
        ("Use location", "Yes"),
        ("APRS", "Home"),
    ]);
    // A column plungle does not know, after the standard ones.
    row_a.push_str(",custom value");
    let row_d = digital_row(&[
        ("Channel Number", "2"),
        ("Channel Name", "Odd Digital"),
        ("DMR ID", "3108123"),
        ("TS1_TA_Tx", "APRS"),
        ("TS2_TA_Tx ID", "Text"),
        ("No Eco", "Yes"),
    ]);
    let channels = format!("{CHANNEL_HEADER},Future Column\n{row_a}\n{row_d},\n");
    let contacts = "Contact Name,ID,ID Type,TS Override\nTG 9,9,Group,1\n";
    let aprs = "APRS config Name,SSID,Via1,Via1 SSID,Via2,Via2 SSID,Icon table,Icon,Comment text,Ambiguity,Use position,Latitude,Longitude,Baud rate setting\nHome,7,WIDE1,1,WIDE2,1,Primary,>,\"Hello, world\",None,Yes,0,0,1200\n";
    let dtmf = "Contact Name,Code\nTest,123A\n";
    let files = fixture_with(&[
        ("Channels.csv", &channels),
        ("Contacts.csv", contacts),
        ("APRS.csv", aprs),
        ("DTMF.csv", dtmf),
    ]);
    let (codeplug, diags) = parse_ok(&files);
    // The unknown column is mentioned, nothing is wrong.
    assert_eq!(by_code(&diags, Code::UnknownColumn).len(), 1);
    assert_eq!(
        diags.count(Severity::Warning) - by_code(&diags, Code::UnresolvedReference).len(),
        1
    );
    // -W+ has no known wattage: reported, treated as the default power.
    let odd = channel(&codeplug, "Odd Analog");
    assert_eq!(odd.power, Power::Default);
    assert_eq!(by_code(&diags, Code::UnsupportedFeature).len(), 1);
    let extras = &odd.extras["opengd77_rt3s"];
    assert_eq!(extras["VOX"], "On");
    assert_eq!(extras["Power"], "-W+");
    assert_eq!(extras["Future Column"], "custom value");
    assert!(!extras.contains_key("No Eco"), "defaults are not stored");

    let (out, gen_diags) = generate(&codeplug);
    assert!(gen_diags.is_empty(), "{gen_diags:?}");
    let channels_out = without_cr(&file_text(&out, "Channels.csv"));
    let header = channels_out.lines().next().unwrap();
    assert_eq!(header, format!("{CHANNEL_HEADER},Future Column"));
    let rows: Vec<&str> = channels_out.lines().skip(1).collect();
    assert_eq!(rows[0], row_a);
    assert_eq!(rows[1], format!("{row_d},"));
    assert_eq!(without_cr(&file_text(&out, "Contacts.csv")), contacts);
    assert_eq!(without_cr(&file_text(&out, "APRS.csv")), aprs);
    assert_eq!(without_cr(&file_text(&out, "DTMF.csv")), dtmf);
}

// --- problems in the input -------------------------------------------------------------------

#[test]
fn missing_channels_file_is_fatal_with_export_steps() {
    let mut files = fixture();
    let without: Vec<(String, Vec<u8>)> = files
        .iter()
        .filter(|f| f.name() != "Channels.csv")
        .map(|f| (f.path.clone(), f.bytes.clone()))
        .collect();
    files = FileSet::new();
    for (path, bytes) in without {
        files.put(&path, bytes);
    }
    let (result, _) = parse(&files);
    let Fatal(d) = result.unwrap_err();
    assert_eq!(d.code, Code::MissingFile);
    assert!(d.message.contains("Channels.csv"));
    assert!(d.help.as_deref().unwrap().contains("Export to CSV"));
}

#[test]
fn binary_channels_file_is_fatal() {
    let mut files = fixture();
    files.put(
        "Channels.csv",
        vec![0x00, 0x01, 0xFF, 0x00, 0x7F, 0x80, 0x00, 0x13],
    );
    let (result, _) = parse(&files);
    let Fatal(d) = result.unwrap_err();
    assert_eq!(d.code, Code::NotText);
}

#[test]
fn text_that_is_not_a_channel_list_reports_missing_columns() {
    let files = fixture_with(&[("Channels.csv", "this is not a codeplug\nat all\n")]);
    let (codeplug, diags) = parse_ok(&files);
    assert!(codeplug.channels.is_empty());
    let missing = by_code(&diags, Code::MissingColumn);
    assert_eq!(missing.len(), 4, "name, type, rx, tx: {missing:?}");
    assert!(missing.iter().all(|d| d.severity == Severity::Error));
    assert!(missing.iter().all(|d| d.location.column.is_some()));
    // Zones can no longer find their channels.
    assert!(!by_code(&diags, Code::UnresolvedReference).is_empty());
}

#[test]
fn missing_optional_files_are_reported_but_not_fatal() {
    let mut files = FileSet::new();
    files.put("Channels.csv", fixture_bytes("Channels.csv"));
    let (codeplug, diags) = parse_ok(&files);
    // The DMR channels refer to contacts and lists that are not there.
    assert_eq!(codeplug.channels.len(), 18);
    let missing = by_code(&diags, Code::MissingFile);
    assert_eq!(missing.len(), 5);
    let severity_of = |file: &str| {
        missing
            .iter()
            .find(|d| d.location.file.as_deref() == Some(file))
            .unwrap()
            .severity
    };
    assert_eq!(severity_of("Contacts.csv"), Severity::Warning);
    assert_eq!(severity_of("Zones.csv"), Severity::Warning);
    assert_eq!(severity_of("TG_Lists.csv"), Severity::Warning);
    assert_eq!(severity_of("APRS.csv"), Severity::Info);
    assert_eq!(severity_of("DTMF.csv"), Severity::Info);
    assert!(!by_code(&diags, Code::UnresolvedReference).is_empty());
    assert!(
        dmr(channel(&codeplug, "D Rep C1S1"))
            .talkgroup_list
            .is_none()
    );
}

#[test]
fn invalid_frequency_skips_the_row_with_line_and_column() {
    let rows = [
        analog_row(&[("Channel Name", "Good")]),
        analog_row(&[("Channel Name", "Bad RX"), ("Rx Frequency", "\t146.5x000")]),
        analog_row(&[("Channel Name", "Bad TX"), ("Tx Frequency", "\t")]),
        analog_row(&[("Channel Name", "Also Good")]),
    ];
    let (codeplug, diags) = parse_ok(&fixture_with(&[("Channels.csv", &channels_csv(&rows))]));
    let names: Vec<&str> = codeplug.channels.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Good", "Also Good"]);
    let skipped = by_code(&diags, Code::RecordSkipped);
    assert_eq!(skipped.len(), 2);
    assert_eq!(skipped[0].severity, Severity::Error);
    assert_eq!(skipped[0].location.file.as_deref(), Some("Channels.csv"));
    assert_eq!(skipped[0].location.line, Some(3));
    assert_eq!(skipped[0].location.column.as_deref(), Some("Rx Frequency"));
    assert!(
        skipped[0].message.contains("Bad RX"),
        "{}",
        skipped[0].message
    );
    assert!(
        skipped[0].message.contains("146.5x000"),
        "{}",
        skipped[0].message
    );
    assert_eq!(skipped[1].location.line, Some(4));
    assert_eq!(skipped[1].location.column.as_deref(), Some("Tx Frequency"));
    assert!(skipped[0].help.is_some());
}

#[test]
fn invalid_soft_values_are_replaced_by_defaults_and_reported() {
    let rows = [
        analog_row(&[
            ("Channel Name", "Bad Power"),
            ("Power", "P12"),
            ("RX Tone", "D999N"),
            ("TX Tone", "abc"),
            ("Squelch", "7 percent"),
            ("Bandwidth (kHz)", "20"),
            ("Rx Only", "Maybe"),
            ("TOT", "soon"),
        ]),
        digital_row(&[
            ("Channel Name", "Bad Colour"),
            ("Colour Code", "16"),
            ("Timeslot", "3"),
        ]),
    ];
    let (codeplug, diags) = parse_ok(&fixture_with(&[("Channels.csv", &channels_csv(&rows))]));
    assert_eq!(codeplug.channels.len(), 2, "rows with soft errors are kept");
    assert_eq!(diags.count(Severity::Error), 0);

    let analog = channel(&codeplug, "Bad Power");
    assert_eq!(analog.power, Power::Default);
    assert_eq!(fm(analog).rx_tone, None);
    assert_eq!(fm(analog).tx_tone, None);
    assert_eq!(fm(analog).squelch, Squelch::Default);
    assert_eq!(fm(analog).bandwidth, FmSettings::WIDE);
    assert!(analog.rx_only, "an unreadable Rx Only must not enable TX");
    assert_eq!(analog.tx_timeout, Timeout::Default);

    let digital = channel(&codeplug, "Bad Colour");
    assert_eq!(dmr(digital).color_code.value(), 1);
    assert_eq!(dmr(digital).timeslot, Timeslot::One);

    let invalid = by_code(&diags, Code::InvalidValue);
    assert_eq!(invalid.len(), 9);
    let find = |line: u64, column: &str| {
        invalid
            .iter()
            .find(|d| d.location.line == Some(line) && d.location.column.as_deref() == Some(column))
            .unwrap_or_else(|| panic!("no InvalidValue at line {line} [{column}]"))
    };
    let power = find(2, "Power");
    assert_eq!(power.change.as_ref().unwrap().before, "P12");
    assert!(power.change.as_ref().unwrap().after.contains("Master"));
    assert!(power.help.is_some());
    assert_eq!(power.location.item.as_ref().unwrap().name, "Bad Power");
    find(2, "RX Tone");
    find(2, "TX Tone");
    find(2, "Squelch");
    find(2, "Bandwidth (kHz)");
    find(2, "Rx Only");
    find(2, "TOT");
    find(3, "Colour Code");
    find(3, "Timeslot");
}

#[test]
fn unknown_references_are_dropped_with_a_warning() {
    let zones =
        "Zone Name,Channel1,Channel2,Channel3\nMixed,VHF Simplex,No Such Channel,UHF Simplex\n";
    let channels = fixture_text("Channels.csv").replace(
        "D Rep C1S1,Digital,\t438.70000,\t433.70000,,1,1,None,Brandmeister,",
        "D Rep C1S1,Digital,\t438.70000,\t433.70000,,1,1,Missing TG,Brandmeister,",
    );
    let (codeplug, diags) = parse_ok(&fixture_with(&[
        ("Zones.csv", zones),
        ("Channels.csv", &channels),
    ]));
    assert_eq!(codeplug.zones[0].channels.len(), 2);
    let unresolved = by_code(&diags, Code::UnresolvedReference);
    assert_eq!(unresolved.len(), 2);
    assert_eq!(unresolved[0].severity, Severity::Warning);
    let zone_diag = unresolved
        .iter()
        .find(|d| d.location.file.as_deref() == Some("Zones.csv"))
        .unwrap();
    assert_eq!(zone_diag.location.line, Some(2));
    assert_eq!(zone_diag.location.column.as_deref(), Some("Channel2"));
    assert!(zone_diag.message.contains("No Such Channel"));
    let channel_diag = unresolved
        .iter()
        .find(|d| d.location.column.as_deref() == Some("Contact"))
        .unwrap();
    assert!(channel_diag.message.contains("Missing TG"));
    assert_eq!(dmr(channel(&codeplug, "D Rep C1S1")).talkgroup, None);
}

#[test]
fn duplicate_names_are_reported_and_resolve_to_the_first() {
    let rows = [
        analog_row(&[("Channel Name", "Twin"), ("Rx Frequency", "\t146.10000")]),
        analog_row(&[("Channel Name", "Twin"), ("Rx Frequency", "\t146.20000")]),
    ];
    let zones = "Zone Name,Channel1\nZ,Twin\n";
    let (codeplug, diags) = parse_ok(&fixture_with(&[
        ("Channels.csv", &channels_csv(&rows)),
        ("Zones.csv", zones),
    ]));
    assert_eq!(codeplug.channels.len(), 2);
    assert_ne!(codeplug.channels[0].id, codeplug.channels[1].id);
    assert_eq!(codeplug.channels[1].id.as_str(), "twin-2");
    let ambiguous = by_code(&diags, Code::AmbiguousName);
    assert_eq!(ambiguous.len(), 1);
    assert_eq!(ambiguous[0].location.line, Some(3));
    assert!(ambiguous[0].message.contains("line 2"));
    assert_eq!(
        codeplug.zones[0].channels,
        vec![codeplug.channels[0].id.clone()]
    );
}

#[test]
fn windows_1252_names_are_decoded_and_written_back() {
    // "Café" with "é" as the single Windows-1252 byte 0xE9, which is not valid UTF-8.
    let latin1: Vec<u8> = channels_csv(&[analog_row(&[("Channel Name", "Café")])])
        .chars()
        .map(|c| if c == 'é' { 0xE9 } else { c as u8 })
        .collect();
    assert!(std::str::from_utf8(&latin1).is_err());
    let mut files = fixture();
    files.put("Channels.csv", latin1);
    let (codeplug, diags) = parse_ok(&files);
    assert_eq!(codeplug.channels[0].name, "Café");
    let detected = by_code(&diags, Code::EncodingDetected);
    assert!(detected.iter().any(|d| d.message.contains("windows-1252")));

    // Written back as the same single byte, without a diagnostic.
    let (out, gen_diags) = generate(&codeplug_with(vec![codeplug.channels[0].clone()]));
    assert!(gen_diags.is_empty(), "{gen_diags:?}");
    let bytes = &out.get("Channels.csv").unwrap().bytes;
    assert!(
        bytes.windows(5).any(|w| w == b"Caf\xE9,"),
        "é is one byte 0xE9"
    );
}

#[test]
fn characters_outside_windows_1252_are_replaced_and_reported() {
    let (out, diags) = generate(&codeplug_with(vec![fm_channel("a", "Ω Radio", "146.52")]));
    assert!(std::str::from_utf8(&out.get("Channels.csv").unwrap().bytes).is_ok());
    let replaced = by_code(&diags, Code::EncodeReplaced);
    assert_eq!(replaced.len(), 1);
    assert_eq!(replaced[0].location.item.as_ref().unwrap().name, "Ω Radio");
    assert!(file_text(&out, "Channels.csv").contains(",? Radio,"));
}

#[test]
fn utf8_input_is_read_as_utf8() {
    let rows = [analog_row(&[("Channel Name", "Café")])];
    let files = fixture_with(&[("Channels.csv", &channels_csv(&rows))]);
    let (codeplug, _) = parse_ok(&files);
    assert_eq!(codeplug.channels[0].name, "Café");
}

#[test]
fn semicolon_delimited_files_are_read() {
    // The same fixture as a German-locale CPS might write it: ';' delimiter, decimal comma.
    let mut replacements = Vec::new();
    for name in ["Channels.csv", "Contacts.csv", "TG_Lists.csv", "Zones.csv"] {
        let mut text = fixture_text(name).replace(',', ";");
        if name == "Channels.csv" {
            // 146.52000 -> 146,52000 (only in the frequency columns) and tones 67.0 -> 67,0.
            text = text
                .lines()
                .map(|line| {
                    line.split(';')
                        .map(|cell| {
                            let numeric =
                                cell.trim().chars().all(|c| c.is_ascii_digit() || c == '.');
                            if numeric && cell.contains('.') {
                                cell.replace('.', ",")
                            } else {
                                cell.to_string()
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(";")
                })
                .collect::<Vec<_>>()
                .join("\n");
        }
        replacements.push((name, text));
    }
    let files = {
        let mut f = fixture();
        for (name, text) in &replacements {
            f.put(name, text.as_bytes().to_vec());
        }
        f
    };
    let (semicolon, diags) = parse_ok(&files);
    assert_eq!(
        diags.count(Severity::Error) + diags.count(Severity::Warning),
        0,
        "{diags:?}"
    );
    let (comma, _) = parse_ok(&fixture());
    assert_eq!(semicolon, comma);
    // Output is always comma-delimited.
    let (out, _) = generate(&semicolon);
    assert_eq!(
        without_cr(&file_text(&out, "Channels.csv")),
        fixture_text("Channels.csv")
    );
}

#[test]
fn older_24_column_channels_file_gets_defaults_and_one_info() {
    // Before APRS and location support the CSV ended at "No Eco" (24 columns).
    let older: String = fixture_text("Channels.csv")
        .lines()
        .map(|line| {
            let cells: Vec<&str> = line.split(',').collect();
            cells[..24].join(",")
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    let (codeplug, diags) = parse_ok(&fixture_with(&[("Channels.csv", &older)]));
    assert_eq!(codeplug.channels.len(), 18);
    assert_eq!(
        diags.count(Severity::Error) + diags.count(Severity::Warning),
        0,
        "{diags:?}"
    );
    let missing = by_code(&diags, Code::MissingColumn);
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].severity, Severity::Info);
    for column in ["APRS", "Latitude", "Longitude", "Use location"] {
        assert!(
            missing[0].message.contains(column),
            "{}",
            missing[0].message
        );
    }
    // Same channels as the 28-column export, and the output is the current 28-column format.
    let (reference, _) = parse_ok(&fixture());
    assert_eq!(codeplug.channels, reference.channels);
    let (out, _) = generate(&codeplug);
    assert_eq!(
        without_cr(&file_text(&out, "Channels.csv")),
        fixture_text("Channels.csv")
    );
}

#[test]
fn columns_are_found_by_name_not_position() {
    // Swap the first two columns.
    let swapped: String = fixture_text("Channels.csv")
        .lines()
        .map(|line| {
            let mut cells: Vec<&str> = line.split(',').collect();
            cells.swap(0, 1);
            cells.join(",")
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    let (codeplug, diags) = parse_ok(&fixture_with(&[("Channels.csv", &swapped)]));
    assert_eq!(
        diags.count(Severity::Warning) + diags.count(Severity::Error),
        0
    );
    assert_eq!(codeplug.channels.len(), 18);
    assert_eq!(codeplug.channels[0].name, "VHF Simplex");
}

#[test]
fn row_with_too_many_values_is_skipped_as_malformed() {
    let rows = [
        analog_row(&[("Channel Name", "Smith, John's repeater")]),
        analog_row(&[("Channel Name", "Fine")]),
    ];
    let (codeplug, diags) = parse_ok(&fixture_with(&[("Channels.csv", &channels_csv(&rows))]));
    assert_eq!(codeplug.channels.len(), 1);
    let malformed = by_code(&diags, Code::CsvMalformed);
    assert_eq!(malformed.len(), 1);
    assert_eq!(malformed[0].location.line, Some(2));
}

#[test]
fn user_encoding_override_is_honored() {
    // 0xE9 as UTF-8 would be invalid; force Windows-1250 so 0xE8 means "č".
    let mut files = fixture();
    let mut bytes = channels_csv(&[analog_row(&[("Channel Name", "Zzz")])]).into_bytes();
    let pos = bytes.windows(3).position(|w| w == b"Zzz").unwrap();
    bytes[pos] = 0xE8;
    files.put("Channels.csv", bytes);
    let mut diags = Diagnostics::new();
    let options = ParseOptions {
        encoding: plungle_core::text::TextEncoding::from_label("windows-1250"),
    };
    let codeplug = driver().parse(&files, &options, &mut diags).unwrap();
    assert_eq!(codeplug.channels[0].name, "čzz");
}

// --- generating ------------------------------------------------------------------------------

#[test]
fn generate_writes_all_six_files_even_for_an_empty_codeplug() {
    let (files, diags) = generate(&Codeplug::default());
    assert!(diags.is_empty());
    assert_eq!(files.len(), 6);
    for name in FILES {
        let expected_header = fixture_text(name);
        assert_eq!(
            without_cr(&file_text(&files, name)).lines().next(),
            expected_header.lines().next()
        );
    }
    assert_eq!(
        without_cr(&file_text(&files, "Channels.csv")),
        format!("{CHANNEL_HEADER}\n")
    );
    assert_eq!(file_text(&files, "DTMF.csv"), "Contact Name,Code\r\n");
}

#[test]
fn power_is_rounded_down_to_an_opengd77_level_and_reported() {
    let mut seven_watts = fm_channel("a", "Seven Watts", "146.52");
    seven_watts.power = Power::watts(7);
    let mut ten_milliwatts = fm_channel("b", "Ten Milliwatts", "146.54");
    ten_milliwatts.power = Power::Milliwatts(10);
    let mut one_and_a_half = fm_channel("c", "One Point Five", "146.56");
    one_and_a_half.power = Power::Milliwatts(1500);
    let mut exact = fm_channel("d", "Exact", "146.58");
    exact.power = Power::watts(2);
    let (files, diags) = generate(&codeplug_with(vec![
        seven_watts,
        ten_milliwatts,
        one_and_a_half,
        exact,
    ]));
    let text = without_cr(&file_text(&files, "Channels.csv"));
    let power_of = |name: &str| -> String {
        text.lines()
            .find(|l| l.contains(&format!(",{name},")))
            .unwrap()
            .split(',')
            .nth(16)
            .unwrap()
            .to_string()
    };
    assert_eq!(power_of("Seven Watts"), "P9");
    assert_eq!(power_of("Ten Milliwatts"), "P1");
    assert_eq!(power_of("One Point Five"), "P5");
    assert_eq!(power_of("Exact"), "P6");

    let changes = by_code(&diags, Code::ValueChanged);
    assert_eq!(changes.len(), 3, "an exact level is not reported");
    let seven = changes.iter().find(|d| d.message.contains("7 W")).unwrap();
    assert_eq!(seven.severity, Severity::Warning);
    assert_eq!(seven.change.as_ref().unwrap().before, "7 W");
    assert_eq!(seven.change.as_ref().unwrap().after, "P9 (5 W)");
    assert_eq!(seven.location.column.as_deref(), Some("Power"));
    assert_eq!(seven.location.item.as_ref().unwrap().name, "Seven Watts");
    let ten = changes
        .iter()
        .find(|d| d.message.contains("0.01 W"))
        .unwrap();
    assert!(
        ten.message.contains("more than requested"),
        "{}",
        ten.message
    );
    assert_eq!(ten.change.as_ref().unwrap().after, "P1 (0.05 W)");
}

#[test]
fn am_channels_long_names_and_duplicates_are_reported_when_generating() {
    let mut am = fm_channel("am", "Airband", "121.5");
    am.mode = Mode::Am(Default::default());
    let long = fm_channel("long", "Twenty Characters 20", "146.52");
    let first = fm_channel("t1", "Twin Name Longer", "146.54");
    let second = fm_channel("t2", "TWIN NAME LONGER", "146.56");
    let zone = Zone {
        id: Id::new("z"),
        name: "Everything Zone Name".into(),
        channels: vec![Id::new("am"), Id::new("long"), Id::new("t1"), Id::new("t2")],
        provenance: None,
        extras: Extras::new(),
    };
    let mut codeplug = codeplug_with(vec![am, long, first, second]);
    codeplug.zones.push(zone);
    let (files, diags) = generate(&codeplug);

    let dropped = by_code(&diags, Code::ItemDropped);
    assert_eq!(dropped.len(), 1);
    assert!(dropped[0].message.contains("Airband"));
    assert_eq!(dropped[0].severity, Severity::Error);

    // "Twenty Characters 20" -> 15 characters.
    let truncated = by_code(&diags, Code::NameTruncated);
    assert!(
        truncated.iter().any(|d| {
            let change = d.change.as_ref().unwrap();
            change.before == "Twenty Characters 20" && change.after == "Twenty Characte"
        }),
        "{truncated:?}"
    );
    // "Twin Name Longer" is 16 characters: cut to 15, and the second twin (the same after
    // cutting, ignoring case) gets a number.
    let renamed = by_code(&diags, Code::NameRenamed);
    assert_eq!(renamed.len(), 1, "{renamed:?}");
    let change = renamed[0].change.as_ref().unwrap();
    assert_eq!(change.before, "TWIN NAME LONGER");
    assert_eq!(change.after, "TWIN NAME LON 2");
    assert_eq!(change.after.chars().count(), 15);
    assert_eq!(renamed[0].location.item.as_ref().unwrap().id, "t2");

    // The zone lost the AM channel, and its remaining members use the final names.
    let dropped_refs = by_code(&diags, Code::ReferenceDropped);
    assert_eq!(dropped_refs.len(), 1);
    assert!(dropped_refs[0].message.contains("Airband"));
    let zones = without_cr(&file_text(&files, "Zones.csv"));
    let zone_row = zones.lines().nth(1).unwrap();
    assert!(
        zone_row.starts_with("Everything Zone,Twenty Characte,"),
        "{zone_row}"
    );
    assert!(
        zone_row.contains(",Twin Name Longe,TWIN NAME LON 2,"),
        "{zone_row}"
    );
    // The zone name itself was cut to 15 characters.
    assert!(
        truncated
            .iter()
            .any(|d| d.change.as_ref().unwrap().before == "Everything Zone Name")
    );
}

#[test]
fn too_many_channels_keeps_the_first_1024_and_names_the_rest() {
    let channels: Vec<Channel> = (0..2000)
        .map(|n| fm_channel(&format!("c{n}"), &format!("Ch {n:04}"), "146.52"))
        .collect();
    let (files, diags) = generate(&codeplug_with(channels));
    let text = without_cr(&file_text(&files, "Channels.csv"));
    assert_eq!(text.lines().count(), 1 + 1024);
    assert!(text.contains(",Ch 1023,"));
    assert!(!text.contains(",Ch 1024,"));
    let dropped = by_code(&diags, Code::ItemDropped);
    assert_eq!(dropped.len(), 1);
    assert_eq!(dropped[0].severity, Severity::Error);
    assert!(dropped[0].message.contains("976"), "{}", dropped[0].message);
    assert!(dropped[0].message.contains("\"Ch 1024\""));
    assert!(
        dropped[0].message.contains("and 968 more"),
        "{}",
        dropped[0].message
    );
}

#[test]
fn list_overflow_and_dangling_references_are_reported() {
    let talkgroups: Vec<Talkgroup> = (1..=40)
        .map(|n| Talkgroup {
            id: Id::new(format!("tg{n}")),
            name: format!("TG {n}"),
            number: DmrNumber::new(n).unwrap(),
            call_type: CallType::Group,
            alert: false,
            provenance: None,
            extras: Extras::new(),
        })
        .collect();
    let mut members: Vec<Id> = talkgroups.iter().map(|t| t.id.clone()).collect();
    members.push(Id::new("ghost"));
    let mut codeplug = codeplug_with(vec![fm_channel("a", "A", "146.52")]);
    codeplug.talkgroups = talkgroups;
    codeplug.talkgroup_lists.push(TalkgroupList {
        id: Id::new("big"),
        name: "Big List".into(),
        talkgroups: members,
        provenance: None,
        extras: Extras::new(),
    });
    let (files, diags) = generate(&codeplug);
    let list_row = without_cr(&file_text(&files, "TG_Lists.csv"));
    let row = list_row.lines().nth(1).unwrap();
    assert_eq!(row.split(',').count(), 33);
    assert!(row.ends_with(",TG 32"));
    let refs = by_code(&diags, Code::ReferenceDropped);
    assert_eq!(refs.len(), 2);
    assert!(
        refs.iter()
            .any(|d| d.message.contains("last 8") && d.message.contains("\"TG 40\""))
    );
    assert!(refs.iter().any(|d| d.message.contains("ghost")));
}

#[test]
fn values_that_cannot_be_written_exactly_are_changed_and_reported() {
    let mut odd = fm_channel("a", "Odd", "146.52");
    odd.rx_frequency = Frequency::from_hz(146_520_005);
    odd.tx_frequency = Frequency::from_hz(146_520_000);
    odd.mode = Mode::Fm(FmSettings {
        bandwidth: Frequency::from_khz(20),
        squelch: Squelch::Percent(97),
        rx_tone: None,
        tx_tone: None,
    });
    odd.tx_timeout = Timeout::Seconds(20);
    odd.tx_permit = plungle_core::model::TxPermit::ChannelFree;
    let (files, diags) = generate(&codeplug_with(vec![odd]));
    let text = without_cr(&file_text(&files, "Channels.csv"));
    let row = text.lines().nth(1).unwrap();
    assert!(row.contains(",\t146.52001,"), "{row}");
    assert!(row.contains(",12.5,"), "{row}");
    assert!(row.contains(",95%,"), "{row}");
    assert!(row.contains(",15,"), "TOT 20 s rounds down to 15 s: {row}");
    let changes = by_code(&diags, Code::ValueChanged);
    assert!(changes.iter().all(|d| d.severity == Severity::Warning));
    let columns: Vec<&str> = changes
        .iter()
        .filter_map(|d| d.location.column.as_deref())
        .collect();
    for expected in ["Rx Frequency", "Bandwidth (kHz)", "Squelch", "TOT"] {
        assert!(columns.contains(&expected), "{expected} in {columns:?}");
    }
    // TX permit has no CSV column: it is reported by model field, in plain words.
    let permit = changes
        .iter()
        .find(|d| d.location.field.as_deref() == Some("tx_permit"))
        .unwrap();
    assert_eq!(permit.location.column, None);
    let change = permit.change.as_ref().unwrap();
    assert_eq!(
        (change.before.as_str(), change.after.as_str()),
        ("channel free", "always")
    );
}

#[test]
fn dmr_channel_writes_contact_and_list_and_blank_analog_columns() {
    let mut channel = fm_channel("d", "DMR One", "438.7");
    channel.mode = Mode::Dmr(DmrSettings {
        timeslot: Timeslot::Two,
        color_code: ColorCode::new(3).unwrap(),
        talkgroup: Some(Id::new("tg")),
        talkgroup_list: None,
        radio_id: None,
    });
    let mut codeplug = codeplug_with(vec![channel]);
    codeplug.talkgroups.push(Talkgroup {
        id: Id::new("tg"),
        name: "Local".into(),
        number: DmrNumber::new(2).unwrap(),
        call_type: CallType::Group,
        alert: false,
        provenance: None,
        extras: Extras::new(),
    });
    let (files, diags) = generate(&codeplug);
    assert!(diags.is_empty(), "{diags:?}");
    let text = without_cr(&file_text(&files, "Channels.csv"));
    assert_eq!(
        text.lines().nth(1).unwrap(),
        "1,DMR One,Digital,\t438.70000,\t438.70000,,3,2,Local,None,None,Off,Off,,,,Master,No,No,No,0,Off,No,No,None,0,0,No"
    );
    assert_eq!(
        without_cr(&file_text(&files, "Contacts.csv"))
            .lines()
            .nth(1)
            .unwrap(),
        "Local,2,Group,Disabled"
    );
}

#[test]
fn names_with_delimiters_are_quoted_and_survive_a_round_trip() {
    let channel = fm_channel("a", "Smith, \"Bob\"", "146.52");
    let (files, diags) = generate(&codeplug_with(vec![channel]));
    assert!(diags.is_empty());
    let text = file_text(&files, "Channels.csv");
    assert!(
        text.contains("1,\"Smith, \"\"Bob\"\"\",Analogue,"),
        "{text}"
    );
    let (codeplug, parse_diags) = parse_ok(&files);
    assert_eq!(
        parse_diags.count(Severity::Warning) + parse_diags.count(Severity::Error),
        0
    );
    // The other four files are headers only; Channels.csv was the one that mattered.
    assert_eq!(codeplug.channels[0].name, "Smith, \"Bob\"");
}

#[test]
fn unsupported_model_data_is_reported_as_information() {
    let mut codeplug = codeplug_with(vec![fm_channel("a", "A", "146.52")]);
    codeplug.scan_lists.push(plungle_core::model::ScanList {
        id: Id::new("s"),
        name: "Scan".into(),
        channels: vec![Id::new("a")],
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
    let (_, diags) = generate(&codeplug);
    let not_written = by_code(&diags, Code::DataNotWritten);
    assert_eq!(not_written.len(), 2);
    assert!(not_written.iter().all(|d| d.severity == Severity::Info));
}

// --- robustness ------------------------------------------------------------------------------

#[test]
fn truncated_and_corrupted_files_never_panic() {
    let original = fixture();
    for name in FILES {
        let bytes = fixture_bytes(name);
        for length in (0..=bytes.len()).filter(|n| n % 9 == 0 || *n + 3 >= bytes.len()) {
            let mut files = original.clone();
            files.put(name, bytes[..length].to_vec());
            let (result, _) = parse(&files);
            if let Ok(codeplug) = result {
                let (generated, _) = generate(&codeplug);
                assert_eq!(generated.len(), 6);
            }
        }
        // Every byte replaced by a quote, a delimiter, or a high byte in turn.
        for replacement in [b'"', b';', 0xFF, b'\n'] {
            for position in (0..bytes.len()).step_by(31) {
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

// --- regressions from the review ------------------------------------------------------------

#[test]
fn stray_quotes_never_swallow_following_rows() {
    // An unclosed quote at the start of a name, and a quote that is not around the whole name.
    let mut rows: Vec<String> = vec![
        analog_row(&[("Channel Name", "\"Home")]),
        analog_row(&[("Channel Name", "\"Net\" VHF")]),
    ];
    for n in 0..15 {
        rows.push(analog_row(&[("Channel Name", &format!("Later {n}"))]));
    }
    let (codeplug, diags) = parse_ok(&fixture_with(&[("Channels.csv", &channels_csv(&rows))]));
    assert_eq!(codeplug.channels.len(), 17, "no row may be lost");
    assert_eq!(codeplug.channels[0].name, "\"Home");
    assert_eq!(
        codeplug.channels[1].name, "\"Net\" VHF",
        "quotes are not dropped"
    );
    assert_eq!(diags.count(Severity::Error), 0, "{diags:?}");

    // An unclosed quote with a comma inside shifts the columns: that row alone is skipped,
    // with a short message, and the rows after it are read.
    let mut rows = vec![analog_row(&[("Channel Name", "\"Home, sweet home")])];
    rows.push(analog_row(&[("Channel Name", "After")]));
    let (codeplug, diags) = parse_ok(&fixture_with(&[("Channels.csv", &channels_csv(&rows))]));
    assert_eq!(codeplug.channels.len(), 1);
    assert_eq!(codeplug.channels[0].name, "After");
    let malformed = by_code(&diags, Code::CsvMalformed);
    assert_eq!(malformed.len(), 1);
    assert_eq!(malformed[0].location.line, Some(2));
    assert!(malformed[0].message.len() < 200, "{}", malformed[0].message);
}

#[test]
fn messages_quote_long_values_in_shortened_form() {
    let long = "x".repeat(500);
    let rows = [analog_row(&[
        ("Channel Name", &long),
        ("Rx Frequency", &long),
    ])];
    let (_, diags) = parse_ok(&fixture_with(&[("Channels.csv", &channels_csv(&rows))]));
    let skipped = by_code(&diags, Code::RecordSkipped);
    assert_eq!(skipped.len(), 1);
    assert!(skipped[0].message.len() < 300, "{}", skipped[0].message);
}

#[test]
fn a_contact_or_list_called_none_is_renamed_and_read_back_correctly() {
    let mut codeplug = codeplug_with(vec![]);
    let mut channel = fm_channel("d", "DMR One", "438.7");
    channel.mode = Mode::Dmr(DmrSettings {
        timeslot: Timeslot::One,
        color_code: ColorCode::new(1).unwrap(),
        talkgroup: Some(Id::new("tg")),
        talkgroup_list: Some(Id::new("list")),
        radio_id: None,
    });
    codeplug.channels.push(channel);
    codeplug.talkgroups.push(Talkgroup {
        id: Id::new("tg"),
        name: "NONE".into(),
        number: DmrNumber::new(2).unwrap(),
        call_type: CallType::Group,
        alert: false,
        provenance: None,
        extras: Extras::new(),
    });
    codeplug.talkgroup_lists.push(TalkgroupList {
        id: Id::new("list"),
        name: "none".into(),
        talkgroups: vec![Id::new("tg")],
        provenance: None,
        extras: Extras::new(),
    });
    let (files, diags) = generate(&codeplug);
    let renamed = by_code(&diags, Code::NameRenamed);
    assert_eq!(renamed.len(), 2, "{renamed:?}");
    assert_eq!(renamed[0].change.as_ref().unwrap().after, "NONE 2");
    assert_eq!(renamed[1].change.as_ref().unwrap().after, "none 2");
    let channels = without_cr(&file_text(&files, "Channels.csv"));
    assert!(
        channels.lines().nth(1).unwrap().contains(",NONE 2,none 2,"),
        "{channels}"
    );

    // Reading back, the channel still has its contact and list.
    let (back, back_diags) = parse_ok(&files);
    assert_eq!(
        back_diags.count(Severity::Warning) + back_diags.count(Severity::Error),
        0
    );
    assert!(dmr(&back.channels[0]).talkgroup.is_some());
    assert!(dmr(&back.channels[0]).talkgroup_list.is_some());

    // A file that already has such a contact is reported when read.
    let contacts = "Contact Name,ID,ID Type,TS Override\nNone,5,Group,Disabled\n";
    let (_, diags) = parse_ok(&fixture_with(&[("Contacts.csv", contacts)]));
    let ambiguous = by_code(&diags, Code::AmbiguousName);
    assert_eq!(ambiguous.len(), 1);
    assert_eq!(ambiguous[0].location.file.as_deref(), Some("Contacts.csv"));
}

#[test]
fn files_are_read_from_one_folder_only() {
    // A parent folder with an export in "a" (only Channels.csv) and a complete one in "b".
    let mut files = FileSet::new();
    files.put("a/Channels.csv", fixture_bytes("Channels.csv"));
    for name in FILES {
        files.put(&format!("b/{name}"), fixture_bytes(name));
    }
    files.put("b/Notes.txt", b"not a csv".to_vec());
    files.put("a/Extra.csv", b"x\n".to_vec());
    let (codeplug, diags) = parse_ok(&files);
    // Nothing from folder b is mixed in: no contacts or zones.
    assert_eq!(codeplug.channels.len(), 18);
    assert!(codeplug.talkgroups.is_empty() && codeplug.zones.is_empty());
    let duplicates = by_code(&diags, Code::DuplicateFile);
    assert_eq!(duplicates.len(), 1);
    assert!(duplicates[0].message.contains("a/Channels.csv"));
    assert!(duplicates[0].message.contains("b/Channels.csv"));
    // The other folder's CSV files are reported as unused (but not the .txt file).
    let unused: Vec<&str> = by_code(&diags, Code::UnusedFile)
        .iter()
        .filter_map(|d| d.location.file.as_deref())
        .collect();
    assert!(unused.contains(&"b/Contacts.csv"), "{unused:?}");
    assert!(unused.contains(&"b/Channels.csv"), "{unused:?}");
    assert!(unused.contains(&"a/Extra.csv"));
    assert!(!unused.iter().any(|f| f.ends_with("Notes.txt")));
    assert!(
        by_code(&diags, Code::UnusedFile)
            .iter()
            .all(|d| d.severity == Severity::Info)
    );

    // A normal folder of exports in a subfolder works and reports nothing unused.
    let mut nested = FileSet::new();
    for name in FILES {
        nested.put(&format!("export/{name}"), fixture_bytes(name));
    }
    let (codeplug, diags) = parse_ok(&nested);
    assert_eq!(codeplug.talkgroups.len(), 9);
    assert!(by_code(&diags, Code::UnusedFile).is_empty());
}

#[test]
fn channels_with_impossible_frequencies_are_left_out() {
    let mut hf = fm_channel("hf", "Twenty Meters", "14.2");
    hf.mode = Mode::Fm(FmSettings {
        bandwidth: FmSettings::WIDE,
        squelch: Squelch::Default,
        rx_tone: None,
        tx_tone: None,
    });
    let mut zero = fm_channel("zero", "Zero", "146.52");
    zero.rx_frequency = Frequency::from_hz(0);
    let mut huge = fm_channel("huge", "Huge", "146.52");
    huge.tx_frequency = Frequency::from_hz(u64::MAX);
    let ok = fm_channel("ok", "Fine", "146.52");
    // Receive-only with an unusable TX frequency: kept, TX frequency replaced by RX.
    let mut listen = fm_channel("listen", "Listen", "146.94");
    listen.rx_only = true;
    listen.tx_frequency = Frequency::from_hz(0);
    let (files, diags) = generate(&codeplug_with(vec![hf, zero, huge, ok, listen]));
    let text = without_cr(&file_text(&files, "Channels.csv"));
    assert_eq!(text.lines().count(), 3, "{text}");
    assert!(
        !text.contains("0.00000") && !text.contains("18446744"),
        "{text}"
    );
    let dropped = by_code(&diags, Code::ItemDropped);
    assert_eq!(dropped.len(), 3);
    assert!(dropped.iter().all(|d| d.severity == Severity::Error));
    assert!(dropped[0].message.contains("Twenty Meters"));
    assert!(
        dropped[0].message.contains("14.2 MHz"),
        "{}",
        dropped[0].message
    );
    assert!(
        dropped[0].message.contains("127-178 MHz"),
        "{}",
        dropped[0].message
    );
    let listen_row = text.lines().nth(2).unwrap();
    assert!(
        listen_row.contains(",\t146.94000,\t146.94000,"),
        "{listen_row}"
    );
    let changed = by_code(&diags, Code::ValueChanged);
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].severity, Severity::Warning);

    // The range is declared for validation, and the fixture is within it.
    let ranges = driver().info().limits.frequency_ranges;
    assert!(!ranges.is_empty());
    let (fixture_codeplug, _) = parse_ok(&fixture());
    for c in &fixture_codeplug.channels {
        for f in [c.rx_frequency, c.tx_frequency] {
            assert!(ranges.iter().any(|(lo, hi)| f >= *lo && f <= *hi), "{f}");
        }
    }
}

#[test]
fn timeout_rounding_and_default_timeout_are_reported() {
    let mut short = fm_channel("s", "Short", "146.52");
    short.tx_timeout = Timeout::Seconds(10);
    let mut long = fm_channel("l", "Long", "146.54");
    long.tx_timeout = Timeout::Seconds(600);
    let mut stepped = fm_channel("t", "Stepped", "146.56");
    stepped.tx_timeout = Timeout::Seconds(100);
    let mut default_a = fm_channel("a", "Default A", "146.58");
    default_a.tx_timeout = Timeout::Default;
    let mut default_b = fm_channel("b", "Default B", "146.60");
    default_b.tx_timeout = Timeout::Default;
    let (files, diags) = generate(&codeplug_with(vec![
        short, long, stepped, default_a, default_b,
    ]));
    let text = without_cr(&file_text(&files, "Channels.csv"));
    let tot = |name: &str| -> String {
        text.lines()
            .find(|l| l.contains(&format!(",{name},")))
            .unwrap()
            .split(',')
            .nth(20)
            .unwrap()
            .to_string()
    };
    assert_eq!(
        tot("Short"),
        "15",
        "under 15 s becomes the 15 s minimum, not 0"
    );
    assert_eq!(tot("Long"), "495");
    assert_eq!(tot("Stepped"), "90", "rounded down to a multiple of 15");
    assert_eq!(tot("Default A"), "0");
    let changes = by_code(&diags, Code::ValueChanged);
    assert_eq!(changes.len(), 3);
    let short = changes
        .iter()
        .find(|d| d.change.as_ref().unwrap().before == "10 s")
        .unwrap();
    assert!(short.message.contains("shortest"), "{}", short.message);
    // The default timeout is mentioned once for the whole codeplug, as information.
    let defaults = by_code(&diags, Code::DefaultApplied);
    assert_eq!(defaults.len(), 1);
    assert_eq!(defaults[0].severity, Severity::Info);
    assert!(
        defaults[0].message.contains("2 channel"),
        "{}",
        defaults[0].message
    );
}
