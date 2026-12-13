//! Tests of the CHIRP CSV driver (`chirp_generic`) against the real export in
//! `fixtures/chirp_generic/basic.csv` and against hand-made input.
//!
//! Intended differences from the legacy driver (`legacy/src/radios/chirp_generic.rs`), checked by
//! running both on the fixture (see docs/radios/chirp_generic.md, "Legacy comparison"):
//! * legacy numbers channels from 1 internally and writes `index - 1`; here `Location` is kept
//!   (extras) when it is not the row's position counted from 0.
//! * legacy reads a missing/odd `Power` by panicking or failing the whole file; here it is a
//!   diagnostic and the channel is kept.
//! * legacy turns a `Duplex` of `off` into receive-only but writes `0.600000` offsets for every
//!   simplex channel; here an offset found in the file is kept.
//! * legacy writes `Power::Default` as `5.0` (no `W`); here it is blank.
//! * legacy writes crossband channels as `split` using a 15% heuristic; here CHIRP's own rule is
//!   used (`split` when TX is more than 70 MHz from RX).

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
    AmSettings, Channel, ChannelScan, Codeplug, DmrSettings, Extras, FmSettings, Id, Mode,
    TxPermit, Zone,
};
use plungle_core::ops::{self, Output};
use plungle_core::package::FileSet;
use plungle_core::text::TextEncoding;
use plungle_core::values::{
    CtcssTone, DcsCode, Frequency, Power, Squelch, Timeout, Timeslot, Tone,
};

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/chirp_generic/basic.csv"
);
const OPENGD77_DIR: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/opengd77_rt3s/basic"
);
const HEADER: &str = "Location,Name,Frequency,Duplex,Offset,Tone,rToneFreq,cToneFreq,DtcsCode,DtcsPolarity,RxDtcsCode,CrossMode,Mode,TStep,Skip,Power,Comment,URCALL,RPT1CALL,RPT2CALL,DVCODE";

// --- helpers ---------------------------------------------------------------------------------

fn driver() -> &'static dyn Driver {
    drivers::find("chirp_generic").expect("driver is registered")
}

fn fixture_bytes() -> Vec<u8> {
    std::fs::read(FIXTURE).expect("fixture file")
}

fn fixture_text() -> String {
    String::from_utf8(fixture_bytes()).expect("fixture is ASCII")
}

fn fixture() -> FileSet {
    package("export.csv", fixture_bytes())
}

fn package(name: &str, bytes: Vec<u8>) -> FileSet {
    let mut files = FileSet::new();
    files.put(name, bytes);
    files
}

fn csv_package(text: &str) -> FileSet {
    package("export.csv", text.as_bytes().to_vec())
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

fn output_text(files: &FileSet) -> String {
    assert_eq!(files.len(), 1, "CHIRP output is a single file");
    let file = files.iter().next().unwrap();
    String::from_utf8(file.bytes.clone()).expect("output is UTF-8")
}

fn without_cr(text: &str) -> String {
    text.replace('\r', "")
}

/// Diagnostics other than the always-present note about the detected encoding.
fn problems(diags: &Diagnostics) -> Vec<&Diagnostic> {
    diags
        .iter()
        .filter(|d| d.code != Code::EncodingDetected)
        .collect()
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
        .get("chirp_generic")?
        .get(key)
        .map(String::as_str)
}

/// One data row, starting from a simplex FM channel with CHIRP's defaults and applying
/// `overrides` (column name, cell text).
fn row(overrides: &[(&str, &str)]) -> String {
    let defaults = [
        ("Location", "0"),
        ("Name", "Test"),
        ("Frequency", "146.520000"),
        ("Duplex", ""),
        ("Offset", "0.600000"),
        ("Tone", ""),
        ("rToneFreq", "88.5"),
        ("cToneFreq", "88.5"),
        ("DtcsCode", "023"),
        ("DtcsPolarity", "NN"),
        ("RxDtcsCode", "023"),
        ("CrossMode", "Tone->Tone"),
        ("Mode", "FM"),
        ("TStep", "5.00"),
        ("Skip", ""),
        ("Power", "5.0W"),
    ];
    HEADER
        .split(',')
        .map(|column| {
            overrides
                .iter()
                .find(|(c, _)| c == &column)
                .or_else(|| defaults.iter().find(|(c, _)| c == &column))
                .map_or("", |(_, v)| *v)
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn csv(rows: &[String]) -> String {
    let mut text = format!("{HEADER}\n");
    for r in rows {
        text.push_str(r);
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

fn with_tones(tx: Option<Tone>, rx: Option<Tone>) -> Channel {
    let mut c = fm_channel("t", "T", "146.52");
    if let Mode::Fm(f) = &mut c.mode {
        f.tx_tone = tx;
        f.rx_tone = rx;
    }
    c
}

fn codeplug_with(channels: Vec<Channel>) -> Codeplug {
    Codeplug {
        channels,
        ..Codeplug::default()
    }
}

/// The cells of data row `n` (0 = first channel) of generated output.
fn cells(files: &FileSet, n: usize) -> Vec<String> {
    output_text(files)
        .lines()
        .nth(n + 1)
        .expect("row exists")
        .split(',')
        .map(str::to_string)
        .collect()
}

// --- registration and detection --------------------------------------------------------------

#[test]
fn driver_is_registered() {
    let info = driver().info();
    assert_eq!(info.id, "chirp_generic");
    assert!(info.can_parse && info.can_generate);
    assert_eq!(info.files, &["chirp.csv"]);
    assert!(info.export_instructions.contains("Export to CSV"));
    assert!(info.import_instructions.contains("Import"));
    use plungle_core::model::ModeKind;
    assert_eq!(info.limits.modes, &[ModeKind::Fm, ModeKind::Am]);
    assert_eq!(info.limits.channels, None);
}

#[test]
fn detects_the_fixture_under_any_name_and_nothing_else() {
    assert_eq!(driver().detect(&fixture()), Detection::Certain);
    assert_eq!(
        driver().detect(&package("whatever/My Radio.CSV", fixture_bytes())),
        Detection::Certain
    );
    // A byte-order mark and leading comment lines are what CHIRP itself tolerates.
    let mut bytes = b"\xef\xbb\xbf# a comment\n".to_vec();
    bytes.extend(fixture_bytes());
    assert_eq!(
        driver().detect(&package("a.csv", bytes)),
        Detection::Certain
    );

    assert_eq!(driver().detect(&FileSet::new()), Detection::No);
    assert_eq!(
        driver().detect(&package("a.csv", b"No.,Channel Name\n".to_vec())),
        Detection::No
    );
    assert_eq!(
        driver().detect(&package("a.txt", fixture_bytes())),
        Detection::No
    );
    assert_eq!(
        driver().detect(&package("a.csv", vec![0, 1, 2, 0, 0, 0xff])),
        Detection::No
    );
}

#[test]
fn does_not_claim_the_opengd77_fixture_and_vice_versa() {
    let opengd77 = drivers::find("opengd77_rt3s").unwrap();
    let mut files = FileSet::new();
    for name in ["Channels.csv", "Contacts.csv", "TG_Lists.csv", "Zones.csv"] {
        let bytes = std::fs::read(format!("{OPENGD77_DIR}/{name}")).unwrap();
        files.put(name, bytes);
    }
    assert_eq!(driver().detect(&files), Detection::No);
    assert_eq!(opengd77.detect(&fixture()), Detection::No);
    // And through the front-end operation: CHIRP is the best match for its own fixture.
    let found = ops::detect(&fixture());
    assert_eq!(found.first().map(|d| d.driver), Some("chirp_generic"));
}

// --- parsing the fixture ---------------------------------------------------------------------

/// (name, rx MHz, tx MHz, rx_only, power in mW, bandwidth kHz, skip, tx tone, rx tone).
type Expected = (
    &'static str,
    &'static str,
    &'static str,
    bool,
    u32,
    &'static str,
    bool,
    Option<&'static str>,
    Option<&'static str>,
);

fn tone_of(text: Option<&str>) -> Option<Tone> {
    text.and_then(|t| if t.starts_with('D') { dcs(t) } else { ctcss(t) })
}

#[test]
fn parses_fixture_field_by_field() {
    let (codeplug, diags) = parse_ok(&fixture());
    assert!(problems(&diags).is_empty(), "{diags:?}");
    assert_eq!(codeplug.source.as_deref(), Some("chirp_generic"));
    assert!(codeplug.zones.is_empty() && codeplug.talkgroups.is_empty());
    assert_eq!(codeplug.channels.len(), 20);

    // Every tone mode of the fixture is in here: (blank), Tone, TSQL, DTCS, and Cross with each
    // of Tone->Tone, DTCS->, ->DTCS, Tone->DTCS, DTCS->Tone, ->Tone, DTCS->DTCS.
    let expected: [Expected; 20] = [
        (
            "10m Simplex",
            "29.6",
            "29.6",
            false,
            50_000,
            "25",
            false,
            None,
            None,
        ),
        (
            "10m Repeater",
            "29.62",
            "29.52",
            false,
            20_000,
            "25",
            true,
            Some("67.0"),
            None,
        ),
        (
            "6m Simplex",
            "52.525",
            "52.525",
            true,
            10_000,
            "25",
            false,
            None,
            None,
        ),
        (
            "6m Repeater",
            "53.01",
            "52.01",
            false,
            5_000,
            "25",
            false,
            Some("254.1"),
            Some("254.1"),
        ),
        (
            "2m Simplex",
            "146.52",
            "146.52",
            false,
            4_000,
            "25",
            false,
            None,
            None,
        ),
        (
            "2m DCS",
            "145.115",
            "144.515",
            false,
            2_500,
            "25",
            false,
            Some("D071N"),
            Some("D071I"),
        ),
        (
            "2m Cross T>T",
            "145.13",
            "145.73",
            false,
            1_000,
            "25",
            false,
            Some("123.0"),
            Some("100.0"),
        ),
        (
            "2m Cross D>-",
            "145.145",
            "144.545",
            false,
            500,
            "25",
            false,
            Some("D754N"),
            None,
        ),
        (
            "2m Cross ->D",
            "145.16",
            "144.56",
            false,
            200,
            "25",
            false,
            None,
            Some("D114I"),
        ),
        (
            "2m Cross T>D",
            "145.175",
            "144.575",
            false,
            100,
            "25",
            false,
            Some("100.0"),
            Some("D332N"),
        ),
        (
            "70cm Cross D>T",
            "438.425",
            "443.425",
            false,
            50_000,
            "25",
            false,
            Some("D606I"),
            Some("141.3"),
        ),
        (
            "70cm Cross ->T",
            "447.025",
            "442.025",
            false,
            50_000,
            "25",
            false,
            None,
            Some("146.2"),
        ),
        (
            "70cm Cross D>D",
            "447.05",
            "442.05",
            false,
            50_000,
            "25",
            false,
            Some("D734I"),
            Some("D047N"),
        ),
        (
            "70cm Not Cross",
            "449.975",
            "444.975",
            false,
            50_000,
            "25",
            false,
            Some("156.7"),
            None,
        ),
        (
            "FRS 8", "467.5625", "467.5625", false, 500, "12.5", true, None, None,
        ),
        (
            "1.25m Simplex",
            "223.5",
            "223.5",
            false,
            50_000,
            "25",
            false,
            None,
            None,
        ),
        (
            "33cm Repeater",
            "919",
            "907",
            false,
            10_000,
            "25",
            false,
            None,
            None,
        ),
        (
            "33cm RX 70cm TX",
            "927",
            "433.7",
            false,
            1_000,
            "12.5",
            false,
            None,
            None,
        ),
        (
            "23cm Repeater",
            "1283.0125",
            "1271.0125",
            false,
            1_000,
            "12.5",
            false,
            None,
            None,
        ),
        (
            "23cm RX ONLY",
            "1299.9",
            "1299.9",
            true,
            50_000,
            "25",
            false,
            None,
            None,
        ),
    ];
    for (i, (name, rx, tx, rx_only, mw, bw, skip, tx_tone, rx_tone)) in expected.iter().enumerate()
    {
        let c = &codeplug.channels[i];
        assert_eq!(&c.name, name);
        assert_eq!(c.rx_frequency, mhz(rx), "{name} rx");
        assert_eq!(c.tx_frequency, mhz(tx), "{name} tx");
        assert_eq!(c.rx_only, *rx_only, "{name} rx_only");
        assert_eq!(c.power, Power::Milliwatts(*mw), "{name} power");
        assert_eq!(fm(c).bandwidth, Frequency::parse_khz(bw).unwrap(), "{name}");
        assert_eq!(c.scan.skip_all, *skip, "{name} skip");
        assert_eq!(fm(c).tx_tone, tone_of(*tx_tone), "{name} tx tone");
        assert_eq!(fm(c).rx_tone, tone_of(*rx_tone), "{name} rx tone");
        assert_eq!(c.tx_permit, TxPermit::Always);
        assert_eq!(c.tx_timeout, Timeout::Default);
        assert_eq!(fm(c).squelch, Squelch::Default);
        // The fixture only holds CHIRP defaults in unused columns, so nothing needs extras.
        assert!(c.extras.is_empty(), "{name}: {:?}", c.extras);
        let p = c.provenance.as_ref().unwrap();
        assert_eq!((p.driver.as_str(), p.line), ("chirp_generic", i as u64 + 2));
    }
}

#[test]
fn same_driver_round_trip_reproduces_the_fixture() {
    let (codeplug, _) = parse_ok(&fixture());
    let (files, diags) = generate(&codeplug);
    assert!(problems(&diags).is_empty(), "{diags:?}");
    let generated = output_text(&files);
    assert!(generated.contains("\r\n"), "CHIRP's csv module writes CRLF");
    assert!(!without_cr(&generated).contains('\r'));
    assert_eq!(without_cr(&generated), fixture_text());
    assert!(!generated.starts_with('\u{feff}'), "no byte-order mark");
}

#[test]
fn json_round_trip_generates_the_same_file() {
    let (codeplug, _) = parse_ok(&fixture());
    let bytes = json::write(&codeplug).unwrap();
    let mut diags = Diagnostics::new();
    let back = json::read("codeplug.json", &bytes, &mut diags).unwrap();
    assert_eq!(back, codeplug);
    assert_eq!(
        output_text(&generate(&codeplug).0),
        output_text(&generate(&back).0)
    );
}

#[test]
fn export_is_a_single_file_for_the_front_ends() {
    let (codeplug, _) = parse_ok(&fixture());
    let outcome = ops::export(&codeplug, "chirp_generic");
    match outcome.value {
        Some(Output::File { name, bytes }) => {
            assert_eq!(name, "chirp.csv");
            assert!(bytes.starts_with(b"Location,Name,"));
        }
        other => panic!("expected a single file, got {other:?}"),
    }
}

// --- extras: what the model can't hold survives a same-driver round trip ----------------------

#[test]
fn unmodeled_columns_survive_a_same_driver_round_trip() {
    let text = csv(&[
        // Gaps in Location; unused tone columns, offset and polarity that are not CHIRP's defaults.
        row(&[
            ("Location", "5"),
            ("Name", "Odd"),
            ("rToneFreq", "100.0"),
            ("cToneFreq", "123.0"),
            ("DtcsCode", "754"),
            ("RxDtcsCode", "047"),
            ("DtcsPolarity", "RN"),
            ("CrossMode", "DTCS->DTCS"),
            ("Offset", "5.000000"),
            ("TStep", "12.50"),
            ("Comment", "hello"),
            ("RPT1CALL", "KE7ABC B"),
            ("Skip", "P"),
        ]),
        row(&[
            ("Location", "9"),
            ("Name", "Next"),
            ("Duplex", "off"),
            ("Offset", "0.500000"),
        ]),
        row(&[
            ("Location", "10"),
            ("Name", "Third"),
            ("Duplex", "split"),
            ("Offset", "146.700000"),
        ]),
    ]);
    let (codeplug, diags) = parse_ok(&csv_package(&text));
    assert!(problems(&diags).is_empty(), "{diags:?}");
    let odd = channel(&codeplug, "Odd");
    assert_eq!(extra(odd, "Location"), Some("5"));
    assert_eq!(extra(odd, "rToneFreq"), Some("100.0"));
    assert_eq!(extra(odd, "Offset"), Some("5.000000"));
    assert_eq!(extra(odd, "Comment"), Some("hello"));
    assert_eq!(extra(odd, "Skip"), Some("P"));
    assert!(!odd.scan.skip_all);
    // `split` within 70 MHz of RX: CHIRP's own rule would say "+", so the spelling is kept.
    assert_eq!(extra(channel(&codeplug, "Third"), "Duplex"), Some("split"));
    assert_eq!(channel(&codeplug, "Third").tx_frequency, mhz("146.7"));
    assert!(channel(&codeplug, "Next").rx_only);

    let (files, diags) = generate(&codeplug);
    assert!(problems(&diags).is_empty(), "{diags:?}");
    assert_eq!(without_cr(&output_text(&files)), text);
}

#[test]
fn unknown_columns_are_reported_and_written_back() {
    let text = format!("{HEADER},Extra Thing\n{},hello\n", row(&[("Name", "A")]));
    let (codeplug, diags) = parse_ok(&csv_package(&text));
    let unknown = by_code(&diags, Code::UnknownColumn);
    assert_eq!(unknown.len(), 1);
    assert!(
        unknown[0].message.contains("CHIRP"),
        "{}",
        unknown[0].message
    );
    assert_eq!(extra(&codeplug.channels[0], "Extra Thing"), Some("hello"));
    let (files, _) = generate(&codeplug);
    assert_eq!(without_cr(&output_text(&files)), text);
}

#[test]
fn location_numbers_that_clash_are_renumbered_with_a_note() {
    let mut a = fm_channel("a", "A", "146.52");
    let mut b = fm_channel("b", "B", "146.55");
    a.extras = BTreeMap::from([(
        "chirp_generic".to_string(),
        BTreeMap::from([("Location".to_string(), "1".to_string())]),
    )]);
    // B has no kept number, so its position (1) clashes with A's.
    b.extras = Extras::new();
    let (files, diags) = generate(&codeplug_with(vec![a, b]));
    assert_eq!(cells(&files, 0)[0], "0");
    assert_eq!(cells(&files, 1)[0], "1");
    let d = by_code(&diags, Code::ValueChanged);
    assert_eq!(d.len(), 1);
    assert_eq!(d[0].severity, Severity::Info);
}

use std::collections::BTreeMap;

// --- parse: duplex, tones, power, modes, and bad values ---------------------------------------

#[test]
fn duplex_and_offset_make_the_transmit_frequency() {
    let text = csv(&[
        row(&[("Name", "plus"), ("Duplex", "+"), ("Offset", "0.600000")]),
        row(&[
            ("Name", "minus"),
            ("Duplex", "-"),
            ("Offset", "5.000000"),
            ("Frequency", "446.000000"),
        ]),
        row(&[
            ("Name", "split"),
            ("Duplex", "split"),
            ("Offset", "433.700000"),
            ("Frequency", "927.000000"),
        ]),
        row(&[("Name", "off"), ("Duplex", "off")]),
        row(&[("Name", "simplex"), ("Offset", "5.000000")]),
    ]);
    let (cp, diags) = parse_ok(&csv_package(&text));
    assert!(problems(&diags).is_empty(), "{diags:?}");
    assert_eq!(channel(&cp, "plus").tx_frequency, mhz("147.12"));
    assert_eq!(channel(&cp, "minus").tx_frequency, mhz("441"));
    assert_eq!(channel(&cp, "split").tx_frequency, mhz("433.7"));
    let off = channel(&cp, "off");
    assert!(off.rx_only);
    assert_eq!(off.tx_frequency, off.rx_frequency);
    // The offset of a simplex channel is unused, not a transmit offset.
    assert_eq!(channel(&cp, "simplex").tx_frequency, mhz("146.52"));
    assert!(!channel(&cp, "simplex").rx_only);
}

#[test]
fn rows_that_would_transmit_on_a_guessed_frequency_are_skipped() {
    let text = csv(&[
        row(&[("Name", "bad duplex"), ("Duplex", "DUP")]),
        row(&[("Name", "bad offset"), ("Duplex", "+"), ("Offset", "abc")]),
        row(&[
            ("Name", "negative"),
            ("Duplex", "-"),
            ("Frequency", "1.0"),
            ("Offset", "5.0"),
        ]),
        row(&[
            ("Name", "zero split"),
            ("Duplex", "split"),
            ("Offset", "0.000000"),
        ]),
        row(&[("Name", "bad freq"), ("Frequency", "14x.5")]),
        row(&[("Name", "no freq"), ("Frequency", "")]),
        row(&[("Name", "good")]),
    ]);
    let (cp, diags) = parse_ok(&csv_package(&text));
    assert_eq!(cp.channels.len(), 1);
    assert_eq!(cp.channels[0].name, "good");
    let skipped = by_code(&diags, Code::RecordSkipped);
    assert_eq!(skipped.len(), 6, "{diags:?}");
    assert!(skipped.iter().all(|d| d.severity == Severity::Error));
    assert!(
        skipped
            .iter()
            .all(|d| d.location.line.is_some() && d.help.is_some())
    );
    let cols: Vec<_> = skipped
        .iter()
        .map(|d| d.location.column.clone().unwrap())
        .collect();
    assert_eq!(
        cols,
        [
            "Duplex",
            "Offset",
            "Offset",
            "Offset",
            "Frequency",
            "Frequency"
        ]
    );
}

#[test]
fn modes_fm_nfm_am_are_read_and_others_are_skipped_with_a_warning() {
    let text = csv(&[
        row(&[("Name", "wide"), ("Mode", "FM")]),
        row(&[("Name", "narrow"), ("Mode", "NFM")]),
        row(&[("Name", "air"), ("Mode", "AM"), ("Frequency", "121.500000")]),
        row(&[("Name", "blank"), ("Mode", "")]),
        row(&[("Name", "dstar"), ("Mode", "DV")]),
        row(&[("Name", "ssb"), ("Mode", "USB")]),
    ]);
    let (cp, diags) = parse_ok(&csv_package(&text));
    assert_eq!(cp.channels.len(), 4);
    assert_eq!(fm(channel(&cp, "wide")).bandwidth, FmSettings::WIDE);
    assert_eq!(fm(channel(&cp, "narrow")).bandwidth, FmSettings::NARROW);
    assert_eq!(fm(channel(&cp, "blank")).bandwidth, FmSettings::WIDE);
    assert!(matches!(channel(&cp, "air").mode, Mode::Am(_)));
    let skipped = by_code(&diags, Code::RecordSkipped);
    assert_eq!(skipped.len(), 2);
    assert!(skipped.iter().all(|d| d.severity == Severity::Warning));
    assert!(skipped[0].message.contains("DV"));
}

#[test]
fn power_is_read_exactly_in_milliwatts() {
    let text = csv(&[
        row(&[("Name", "a"), ("Power", "50W")]),
        row(&[("Name", "b"), ("Power", "5.0W")]),
        row(&[("Name", "c"), ("Power", "0.25W")]),
        row(&[("Name", "d"), ("Power", "12")]),
        row(&[("Name", "e"), ("Power", "")]),
        row(&[("Name", "f"), ("Power", "High")]),
        row(&[("Name", "g"), ("Power", "0.0001W")]),
        row(&[("Name", "h"), ("Power", "0W")]),
    ]);
    let (cp, diags) = parse_ok(&csv_package(&text));
    let power = |n: &str| channel(&cp, n).power;
    assert_eq!(power("a"), Power::Milliwatts(50_000));
    assert_eq!(power("b"), Power::Milliwatts(5_000));
    assert_eq!(power("c"), Power::Milliwatts(250));
    assert_eq!(power("d"), Power::Milliwatts(12_000));
    assert_eq!(power("e"), Power::Default);
    // Anything that is not a wattage is reported, read as the default, and kept for CHIRP output.
    for name in ["f", "g", "h"] {
        assert_eq!(power(name), Power::Default, "{name}");
    }
    assert_eq!(extra(channel(&cp, "f"), "Power"), Some("High"));
    let unsupported = by_code(&diags, Code::UnsupportedFeature);
    assert_eq!(unsupported.len(), 3);
    assert_eq!(unsupported[0].location.column.as_deref(), Some("Power"));

    // ...and a radio-specific label round-trips.
    let (files, _) = generate(&cp);
    let f_row = output_text(&files);
    assert!(f_row.contains(",High,"), "{f_row}");
}

#[test]
fn bad_tone_values_become_no_tone_with_a_warning() {
    let text = csv(&[
        row(&[("Name", "tone mode"), ("Tone", "Bogus")]),
        row(&[
            ("Name", "reverse"),
            ("Tone", "TSQL-R"),
            ("cToneFreq", "100.0"),
        ]),
        row(&[("Name", "freq"), ("Tone", "Tone"), ("rToneFreq", "abc")]),
        row(&[("Name", "dcs"), ("Tone", "DTCS"), ("DtcsCode", "999")]),
        row(&[("Name", "pol"), ("Tone", "DTCS"), ("DtcsPolarity", "XX")]),
        row(&[("Name", "cross"), ("Tone", "Cross"), ("CrossMode", "Nope")]),
        row(&[("Name", "skip"), ("Skip", "Q")]),
        row(&[("Name", "loc"), ("Location", "x")]),
    ]);
    let (cp, diags) = parse_ok(&csv_package(&text));
    assert_eq!(cp.channels.len(), 8);
    for c in &cp.channels {
        assert_eq!((fm(c).tx_tone, fm(c).rx_tone), (None, None), "{}", c.name);
    }
    let invalid = by_code(&diags, Code::InvalidValue);
    assert_eq!(invalid.len(), 8, "{invalid:?}");
    assert!(
        invalid
            .iter()
            .all(|d| d.help.is_some() && d.location.line.is_some())
    );
}

#[test]
fn a_file_with_only_one_tone_column_uses_it_for_both() {
    // CHIRP's own loader does the same for old files (`_clean_tmode`).
    let text = "Location,Name,Frequency,Tone,cToneFreq\n0,A,146.52,TSQL,100.0\n";
    let (cp, _) = parse_ok(&csv_package(text));
    assert_eq!(fm(&cp.channels[0]).tx_tone, ctcss("100.0"));
    assert_eq!(fm(&cp.channels[0]).rx_tone, ctcss("100.0"));
}

#[test]
fn comment_lines_are_ignored_and_line_numbers_stay_right() {
    let mut text = String::from("# made by chirp\n");
    text.push_str(&csv(&[
        row(&[("Name", "ok")]),
        "# another\n".to_string().trim_end().to_string(),
        row(&[("Name", "bad"), ("Frequency", "x")]),
    ]));
    let (cp, diags) = parse_ok(&csv_package(&text));
    assert_eq!(cp.channels.len(), 1);
    assert_eq!(cp.channels[0].provenance.as_ref().unwrap().line, 3);
    assert_eq!(
        by_code(&diags, Code::RecordSkipped)[0].location.line,
        Some(5)
    );
}

#[test]
fn semicolon_files_with_decimal_commas_are_read() {
    let text = "Location;Name;Frequency;Duplex;Offset;Tone;rToneFreq;Power\n0;A;146,940000;-;0,600000;Tone;100,0;5,0W\n";
    let (cp, diags) = parse_ok(&csv_package(text));
    assert!(by_code(&diags, Code::RecordSkipped).is_empty(), "{diags:?}");
    let c = &cp.channels[0];
    assert_eq!(c.rx_frequency, mhz("146.94"));
    assert_eq!(c.tx_frequency, mhz("146.34"));
    assert_eq!(fm(c).tx_tone, ctcss("100.0"));
    assert_eq!(c.power, Power::Milliwatts(5_000));
}

#[test]
fn rows_with_too_many_values_are_skipped_as_malformed() {
    let text = csv(&[
        row(&[("Name", "ok")]),
        format!("{},1,2", row(&[("Name", "long")])),
    ]);
    let (cp, diags) = parse_ok(&csv_package(&text));
    assert_eq!(cp.channels.len(), 1);
    assert_eq!(by_code(&diags, Code::CsvMalformed).len(), 1);
}

#[test]
fn names_may_be_empty_duplicated_quoted_and_unicode() {
    let text = csv(&[
        row(&[("Name", "")]),
        row(&[("Name", "Same")]),
        row(&[("Name", "Same")]),
        row(&[("Name", "\"a, \"\"b\"\"\"")]),
        row(&[("Name", "Zürich ¤ 東京")]),
    ]);
    let (cp, diags) = parse_ok(&csv_package(&text));
    assert!(problems(&diags).is_empty(), "{diags:?}");
    let names: Vec<&str> = cp.channels.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["", "Same", "Same", "a, \"b\"", "Zürich ¤ 東京"]);
    let ids: std::collections::HashSet<_> = cp.channels.iter().map(|c| &c.id).collect();
    assert_eq!(ids.len(), 5);
    let (files, _) = generate(&cp);
    let (back, _) = parse_ok(&package(
        "o.csv",
        files.iter().next().unwrap().bytes.clone(),
    ));
    assert_eq!(
        back.channels
            .iter()
            .map(|c| c.name.clone())
            .collect::<Vec<_>>(),
        names
    );
}

// --- file selection and errors ----------------------------------------------------------------

#[test]
fn no_csv_is_fatal_with_export_steps() {
    let (result, _) = parse(&package("notes.txt", b"hi".to_vec()));
    let Err(Fatal(d)) = result else {
        panic!("expected an error")
    };
    assert_eq!(d.code, Code::MissingFile);
    assert!(d.help.as_deref().unwrap().contains("Export to CSV"));
    let (result, _) = parse(&FileSet::new());
    assert!(result.is_err());
}

#[test]
fn binary_file_is_fatal() {
    let (result, _) = parse(&package("x.csv", vec![0, 159, 146, 150, 0, 0, 0, 1]));
    let Err(Fatal(d)) = result else {
        panic!("expected an error")
    };
    assert_eq!(d.code, Code::NotText);
}

#[test]
fn another_formats_csv_reports_missing_columns() {
    let bytes = std::fs::read(format!("{OPENGD77_DIR}/Channels.csv")).unwrap();
    let (cp, diags) = parse_ok(&package("Channels.csv", bytes));
    assert!(cp.channels.is_empty());
    let missing = by_code(&diags, Code::MissingColumn);
    assert_eq!(missing.len(), 2, "{diags:?}");
    assert!(missing.iter().all(|d| d.severity == Severity::Error));
}

#[test]
fn only_one_csv_is_read_and_the_others_are_mentioned() {
    let mut files = fixture();
    files.put("other.csv", b"a,b\n1,2\n".to_vec());
    files.put("zz/second.csv", fixture_bytes());
    let (cp, diags) = parse_ok(&files);
    assert_eq!(cp.channels.len(), 20);
    assert_eq!(by_code(&diags, Code::UnusedFile).len(), 2);
}

#[test]
fn empty_file_and_header_only_file_do_not_panic() {
    let (cp, diags) = parse_ok(&csv_package(""));
    assert!(cp.channels.is_empty());
    assert_eq!(by_code(&diags, Code::CsvMalformed).len(), 1);
    let (cp, _) = parse_ok(&csv_package(HEADER));
    assert!(cp.channels.is_empty());
}

#[test]
fn missing_optional_columns_get_defaults_and_one_info() {
    let text = "Name,Frequency\nA,146.52\n";
    let (cp, diags) = parse_ok(&csv_package(text));
    assert_eq!(cp.channels.len(), 1);
    assert_eq!(cp.channels[0].power, Power::Default);
    let missing = by_code(&diags, Code::MissingColumn);
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].severity, Severity::Info);
}

#[test]
fn truncated_and_corrupted_files_never_panic() {
    let text = fixture_text();
    for cut in (0..text.len()).step_by(37) {
        if text.is_char_boundary(cut) {
            let _ = parse(&csv_package(&text[..cut]));
        }
    }
    for i in (0..text.len()).step_by(13) {
        let mut bytes = text.clone().into_bytes();
        bytes[i] = b'"';
        let _ = parse(&package("x.csv", bytes.clone()));
        bytes[i] = 0xff;
        let _ = parse(&package("x.csv", bytes));
    }
}

// --- encoding ---------------------------------------------------------------------------------

#[test]
fn utf8_with_and_without_bom_is_read_and_output_is_plain_utf8() {
    let text = csv(&[row(&[("Name", "Grüße 東京")])]);
    for bytes in [
        text.clone().into_bytes(),
        [b"\xef\xbb\xbf".as_slice(), text.as_bytes()].concat(),
    ] {
        let (cp, diags) = parse_ok(&package("a.csv", bytes));
        assert_eq!(cp.channels[0].name, "Grüße 東京");
        assert!(by_code(&diags, Code::DecodeReplaced).is_empty());
        let (files, diags) = generate(&cp);
        assert!(diags.is_empty());
        let bytes = &files.iter().next().unwrap().bytes;
        assert!(!bytes.starts_with(b"\xef\xbb\xbf"));
        assert!(String::from_utf8_lossy(bytes).contains("Grüße 東京"));
    }
}

fn windows_1252(text: &str) -> Vec<u8> {
    encoding_rs::WINDOWS_1252.encode(text).0.into_owned()
}

#[test]
fn windows_1252_input_is_read_when_it_is_not_utf8() {
    let bytes = windows_1252(&csv(&[row(&[("Name", "Café")])]));
    let (cp, _) = parse_ok(&package("a.csv", bytes));
    assert_eq!(cp.channels[0].name, "Café");
}

#[test]
fn user_encoding_override_is_honored() {
    let bytes = windows_1252(&csv(&[row(&[("Name", "Café")])]));
    let mut diags = Diagnostics::new();
    let options = ParseOptions {
        encoding: Some(TextEncoding::WINDOWS_1252),
    };
    let cp = driver()
        .parse(&package("a.csv", bytes), &options, &mut diags)
        .unwrap();
    assert_eq!(cp.channels[0].name, "Café");
}

// --- generating: tone matrix ------------------------------------------------------------------

#[test]
fn generated_tone_columns_for_every_combination() {
    // (tx, rx) → Tone, rToneFreq, cToneFreq, DtcsCode, DtcsPolarity, RxDtcsCode, CrossMode
    #[rustfmt::skip]
    let cases: [(Option<Tone>, Option<Tone>, [&str; 7]); 15] = [
        (None, None, ["", "88.5", "88.5", "023", "NN", "023", "Tone->Tone"]),
        (ctcss("100.0"), None, ["Tone", "100.0", "88.5", "023", "NN", "023", "Tone->Tone"]),
        (None, ctcss("100.0"), ["Cross", "88.5", "100.0", "023", "NN", "023", "->Tone"]),
        (ctcss("100.0"), ctcss("100.0"), ["TSQL", "88.5", "100.0", "023", "NN", "023", "Tone->Tone"]),
        (ctcss("100.0"), ctcss("123.0"), ["Cross", "100.0", "123.0", "023", "NN", "023", "Tone->Tone"]),
        (dcs("D023N"), dcs("D023N"), ["DTCS", "88.5", "88.5", "023", "NN", "023", "Tone->Tone"]),
        (dcs("D023N"), dcs("D023I"), ["DTCS", "88.5", "88.5", "023", "NR", "023", "Tone->Tone"]),
        (dcs("D023I"), dcs("D023I"), ["DTCS", "88.5", "88.5", "023", "RR", "023", "Tone->Tone"]),
        (dcs("D023N"), dcs("D047N"), ["Cross", "88.5", "88.5", "023", "NN", "047", "DTCS->DTCS"]),
        (dcs("D754I"), None, ["Cross", "88.5", "88.5", "754", "RN", "023", "DTCS->"]),
        (None, dcs("D114I"), ["Cross", "88.5", "88.5", "023", "NR", "114", "->DTCS"]),
        (ctcss("100.0"), dcs("D332N"), ["Cross", "100.0", "88.5", "023", "NN", "332", "Tone->DTCS"]),
        (dcs("D606I"), ctcss("141.3"), ["Cross", "88.5", "141.3", "606", "RN", "023", "DTCS->Tone"]),
        (dcs("D734I"), dcs("D047N"), ["Cross", "88.5", "88.5", "734", "RN", "047", "DTCS->DTCS"]),
        (dcs("D754N"), None, ["Cross", "88.5", "88.5", "754", "NN", "023", "DTCS->"]),
    ];
    for (tx, rx, expected) in cases {
        let (files, diags) = generate(&codeplug_with(vec![with_tones(tx, rx)]));
        assert!(problems(&diags).is_empty(), "{diags:?}");
        let c = cells(&files, 0);
        assert_eq!(&c[5..12], expected, "tx {tx:?} rx {rx:?}");
        // Reading it back gives the same tones.
        let (back, _) = parse_ok(&package(
            "o.csv",
            files.iter().next().unwrap().bytes.clone(),
        ));
        assert_eq!(
            (fm(&back.channels[0]).tx_tone, fm(&back.channels[0]).rx_tone),
            (tx, rx),
            "{expected:?}"
        );
    }
}

#[test]
fn tsql_and_cross_with_equal_tones_mean_the_same_thing() {
    let text = csv(&[
        row(&[
            ("Name", "A"),
            ("Tone", "Cross"),
            ("rToneFreq", "100.0"),
            ("cToneFreq", "100.0"),
        ]),
        row(&[
            ("Name", "B"),
            ("Tone", "Cross"),
            ("CrossMode", "DTCS->DTCS"),
            ("DtcsCode", "023"),
            ("RxDtcsCode", "023"),
            ("DtcsPolarity", "NR"),
        ]),
    ]);
    let (cp, _) = parse_ok(&csv_package(&text));
    let (files, _) = generate(&cp);
    assert_eq!(&cells(&files, 0)[5..7], ["TSQL", "88.5"]);
    assert_eq!(&cells(&files, 1)[5], "DTCS");
    assert_eq!(&cells(&files, 1)[9], "NR");
}

// --- generating: frequencies, power, mode, names ----------------------------------------------

fn channel_cells(c: Channel) -> (Vec<String>, Diagnostics) {
    let (files, diags) = generate(&codeplug_with(vec![c]));
    (cells(&files, 0), diags)
}

#[test]
fn duplex_cells_follow_chirps_rules() {
    let mut c = fm_channel("a", "A", "146.94");
    c.tx_frequency = mhz("146.34");
    assert_eq!(
        &channel_cells(c.clone()).0[2..5],
        ["146.940000", "-", "0.600000"]
    );
    c.tx_frequency = mhz("147.54");
    assert_eq!(&channel_cells(c.clone()).0[3..5], ["+", "0.600000"]);
    // More than 70 MHz apart: split, Offset holds the TX frequency.
    c.tx_frequency = mhz("433.7");
    assert_eq!(&channel_cells(c.clone()).0[3..5], ["split", "433.700000"]);
    c.tx_frequency = mhz("146.94");
    assert_eq!(&channel_cells(c.clone()).0[3..5], ["", "0.600000"]);
    // Receive-only never gets a transmit offset.
    c.rx_only = true;
    c.tx_frequency = mhz("147.54");
    assert_eq!(&channel_cells(c).0[3..5], ["off", "0.600000"]);
}

#[test]
fn power_cells_use_chirps_spelling() {
    let cases = [
        (Power::Milliwatts(50_000), "50W"),
        (Power::Milliwatts(10_000), "10W"),
        (Power::Milliwatts(5_000), "5.0W"),
        (Power::Milliwatts(500), "0.5W"),
        (Power::Milliwatts(250), "0.25W"),
        (Power::Milliwatts(12_500), "12.5W"),
        (Power::Milliwatts(50), "0.05W"),
        (Power::Default, ""),
    ];
    for (power, expected) in cases {
        let mut c = fm_channel("a", "A", "146.52");
        c.power = power;
        assert_eq!(channel_cells(c).0[15], expected, "{power:?}");
    }
}

#[test]
fn modes_and_bandwidths_are_written_and_odd_bandwidths_reported() {
    let mut c = fm_channel("a", "A", "146.52");
    assert_eq!(channel_cells(c.clone()).0[12], "FM");
    if let Mode::Fm(f) = &mut c.mode {
        f.bandwidth = FmSettings::NARROW;
    }
    assert_eq!(channel_cells(c.clone()).0[12], "NFM");
    if let Mode::Fm(f) = &mut c.mode {
        f.bandwidth = Frequency::from_khz(20);
    }
    let (cells, diags) = channel_cells(c.clone());
    assert_eq!(cells[12], "NFM");
    let changed = by_code(&diags, Code::ValueChanged);
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].location.column.as_deref(), Some("Mode"));
    c.mode = Mode::Am(AmSettings::default());
    let (cells, diags) = channel_cells(c);
    assert_eq!((cells[12].as_str(), cells[5].as_str()), ("AM", ""));
    assert!(diags.is_empty());
}

#[test]
fn skip_flags_are_written() {
    let mut c = fm_channel("a", "A", "146.52");
    c.scan.skip_all = true;
    assert_eq!(channel_cells(c).0[14], "S");
}

#[test]
fn names_with_control_characters_are_cleaned_and_reported() {
    let c = fm_channel("a", "A\nB, \"C\"", "146.52");
    let (files, diags) = generate(&codeplug_with(vec![c]));
    assert_eq!(by_code(&diags, Code::NameRenamed).len(), 1);
    assert!(output_text(&files).contains("\"A B, \"\"C\"\"\""));
    // There is no name limit: a long name is written as it is.
    let long = "x".repeat(60);
    let (files, diags) = generate(&codeplug_with(vec![fm_channel("a", &long, "146.52")]));
    assert!(diags.is_empty());
    assert!(output_text(&files).contains(&long));
}

#[test]
fn empty_codeplug_writes_only_the_header() {
    let (files, diags) = generate(&Codeplug::default());
    assert!(diags.is_empty());
    assert_eq!(without_cr(&output_text(&files)), format!("{HEADER}\n"));
}

// --- generating: what CHIRP cannot hold --------------------------------------------------------

fn dmr_channel(id: &str, name: &str) -> Channel {
    let mut c = fm_channel(id, name, "438.7");
    c.mode = Mode::Dmr(DmrSettings {
        timeslot: Timeslot::One,
        color_code: plungle_core::values::ColorCode::new(1).unwrap(),
        talkgroup: None,
        talkgroup_list: None,
        radio_id: None,
    });
    c
}

#[test]
fn dmr_channels_are_left_out_and_reported_once() {
    let mut cp = codeplug_with(vec![
        fm_channel("a", "Analog", "146.52"),
        dmr_channel("d1", "DMR One"),
        dmr_channel("d2", "DMR Two"),
    ]);
    cp.zones.push(Zone {
        id: Id::new("z"),
        name: "Z".into(),
        channels: vec![Id::new("a")],
        provenance: None,
        extras: Extras::new(),
    });
    let (files, diags) = generate(&cp);
    assert_eq!(output_text(&files).lines().count(), 2);
    let dropped = by_code(&diags, Code::ItemDropped);
    assert_eq!(dropped.len(), 1);
    assert_eq!(dropped[0].severity, Severity::Error);
    assert!(dropped[0].message.contains("DMR One") && dropped[0].message.contains("2 DMR"));
    let info = by_code(&diags, Code::DataNotWritten);
    assert_eq!(info.len(), 1);
    assert!(info[0].message.contains("1 zone"));
    assert_eq!(info[0].severity, Severity::Info);

    // The generic pre-check says the same, before exporting.
    let validated =
        plungle_core::validate::validate_target(&cp, &driver().info().limits, driver().info().name);
    let modes: Vec<_> = validated
        .iter()
        .filter(|d| d.code == Code::ModeUnsupported)
        .collect();
    assert_eq!(modes.len(), 2);
}

#[test]
fn values_chirp_cannot_store_are_reported() {
    let mut c = fm_channel("a", "A", "146.52");
    c.tx_permit = TxPermit::ChannelFree;
    c.tx_timeout = Timeout::Seconds(60);
    if let Mode::Fm(f) = &mut c.mode {
        f.squelch = Squelch::Percent(15);
    }
    c.scan.skip_zone = true;
    let (_, diags) = generate(&codeplug_with(vec![c]));
    let permit = by_code(&diags, Code::ValueChanged);
    assert_eq!(permit.len(), 1);
    assert!(permit[0].message.contains("TX permit"));
    assert_eq!(by_code(&diags, Code::DataNotWritten).len(), 2);
    assert!(diags.iter().all(|d| d.severity != Severity::Error));
}

// --- cross-driver ------------------------------------------------------------------------------

fn opengd77_fixture() -> FileSet {
    let mut files = FileSet::new();
    for name in [
        "Channels.csv",
        "Contacts.csv",
        "TG_Lists.csv",
        "Zones.csv",
        "APRS.csv",
        "DTMF.csv",
    ] {
        files.put(
            name,
            std::fs::read(format!("{OPENGD77_DIR}/{name}")).unwrap(),
        );
    }
    files
}

#[test]
fn opengd77_fixture_to_chirp_reports_dmr_and_keeps_fm() {
    let opengd77 = drivers::find("opengd77_rt3s").unwrap();
    let mut diags = Diagnostics::new();
    let source = opengd77
        .parse(&opengd77_fixture(), &ParseOptions::default(), &mut diags)
        .unwrap();
    assert_eq!(source.channels.len(), 18);

    let (files, diags) = generate(&source);
    // 5 digital channels are left out, with one error naming them.
    let dropped = by_code(&diags, Code::ItemDropped);
    assert_eq!(dropped.len(), 1);
    assert!(
        dropped[0].message.contains("5 DMR"),
        "{}",
        dropped[0].message
    );
    assert!(dropped[0].message.contains("D Rep C1S1"));
    // Zones, talkgroups and lists are reported as not written.
    assert_eq!(by_code(&diags, Code::DataNotWritten).len(), 2);

    let (back, back_diags) = parse_ok(&package(
        "o.csv",
        files.iter().next().unwrap().bytes.clone(),
    ));
    assert!(problems(&back_diags).is_empty(), "{back_diags:?}");
    assert_eq!(back.channels.len(), 13);
    for original in source
        .channels
        .iter()
        .filter(|c| matches!(c.mode, Mode::Fm(_)))
    {
        let c = channel(&back, &original.name);
        assert_eq!(c.rx_frequency, original.rx_frequency, "{}", c.name);
        assert_eq!(c.rx_only, original.rx_only, "{}", c.name);
        if !original.rx_only {
            assert_eq!(c.tx_frequency, original.tx_frequency, "{}", c.name);
        }
        assert_eq!(fm(c).bandwidth, fm(original).bandwidth);
        assert_eq!(fm(c).tx_tone, fm(original).tx_tone, "{}", c.name);
        assert_eq!(fm(c).rx_tone, fm(original).rx_tone, "{}", c.name);
    }
    // OpenGD77 power levels are exact watts in CHIRP's file.
    assert_eq!(channel(&back, "FRS 01").power, Power::Milliwatts(500));
    assert_eq!(
        channel(&back, "Squelch Open").power,
        Power::Milliwatts(1000)
    );
    // Master (default) power is blank.
    assert_eq!(channel(&back, "VHF Simplex").power, Power::Default);
}

#[test]
fn chirp_fixture_to_opengd77_is_accepted_with_changes_reported() {
    let (cp, _) = parse_ok(&fixture());
    let opengd77 = drivers::find("opengd77_rt3s").unwrap();
    let mut diags = Diagnostics::new();
    let files = opengd77
        .generate(&cp, &GenerateOptions::default(), &mut diags)
        .unwrap();
    let channels = String::from_utf8(files.get("Channels.csv").unwrap().bytes.clone()).unwrap();
    // Only the 2m/70cm channels and FRS 8 fit the OpenGD77 radios' frequency ranges.
    assert_eq!(channels.lines().count(), 12);
    assert!(channels.contains("2m DCS"));
    // 33cm (927 MHz) and 23cm (1283 MHz) are outside OpenGD77's range and are reported.
    let dropped = by_code(&diags, Code::ItemDropped);
    assert!(dropped.iter().any(|d| d.message.contains("33cm Repeater")));
    // Reading OpenGD77's output back gives the same tones as CHIRP had.
    let mut back_diags = Diagnostics::new();
    let back = opengd77
        .parse(&files, &ParseOptions::default(), &mut back_diags)
        .unwrap();
    for name in ["2m DCS", "2m Cross T>D", "70cm Cross D>D", "70cm Cross D>T"] {
        let before = channel(&cp, name);
        let after = channel(&back, name);
        assert_eq!(fm(before).tx_tone, fm(after).tx_tone, "{name}");
        assert_eq!(fm(before).rx_tone, fm(after).rx_tone, "{name}");
    }
}

// --- review fixes ----------------------------------------------------------------------------

#[test]
fn am_rows_keep_their_tone_columns_and_warn() {
    let text = csv(&[
        row(&[
            ("Name", "Air"),
            ("Frequency", "121.500000"),
            ("Mode", "AM"),
            ("Tone", "Tone"),
            ("rToneFreq", "100.0"),
        ]),
        row(&[("Location", "1"), ("Name", "Plain AM"), ("Mode", "AM")]),
    ]);
    let (cp, diags) = parse_ok(&csv_package(&text));
    assert!(matches!(channel(&cp, "Air").mode, Mode::Am(_)));
    // Only the AM row with a tone mode warns; the other has nothing to lose.
    let warned = by_code(&diags, Code::UnsupportedFeature);
    assert_eq!(warned.len(), 1);
    assert_eq!(warned[0].severity, Severity::Warning);
    assert_eq!(warned[0].location.column.as_deref(), Some("Tone"));
    assert_eq!(extra(channel(&cp, "Air"), "Tone"), Some("Tone"));
    assert_eq!(extra(channel(&cp, "Air"), "rToneFreq"), Some("100.0"));
    assert_eq!(extra(channel(&cp, "Plain AM"), "Tone"), None);
    assert_eq!(extra(channel(&cp, "Plain AM"), "rToneFreq"), None);
    let (files, _) = generate(&cp);
    assert_eq!(without_cr(&output_text(&files)), text);
}

#[test]
fn unreadable_power_warning_says_the_level_is_unknown() {
    let text = csv(&[row(&[("Name", "A"), ("Power", "Low")])]);
    let (cp, diags) = parse_ok(&csv_package(&text));
    let d = by_code(&diags, Code::UnsupportedFeature);
    assert_eq!(d.len(), 1);
    assert!(d[0].message.contains("unknown"), "{}", d[0].message);
    assert!(d[0].message.contains("lowest"), "{}", d[0].message);
    assert_eq!(cp.channels[0].power, Power::Default);
    assert_eq!(extra(&cp.channels[0], "Power"), Some("Low"));
}

#[test]
fn written_power_never_differs_from_the_source() {
    for mw in [
        1, 50, 100, 250, 499, 500, 1_000, 2_500, 5_000, 9_999, 10_000, 12_500, 50_000,
    ] {
        let mut c = fm_channel("a", "A", "146.52");
        c.power = Power::Milliwatts(mw);
        let (files, _) = generate(&codeplug_with(vec![c]));
        let (back, _) = parse_ok(&package(
            "o.csv",
            files.iter().next().unwrap().bytes.clone(),
        ));
        assert_eq!(back.channels[0].power, Power::Milliwatts(mw), "{mw} mW");
    }
    // The default power is written blank, not as any level.
    assert_eq!(channel_cells(fm_channel("a", "A", "146.52")).0[15], "");
}

#[test]
fn receive_only_channel_with_a_different_tx_frequency_reports_the_loss() {
    let mut c = fm_channel("a", "A", "146.52");
    c.rx_only = true;
    c.tx_frequency = mhz("147.12");
    let (cells, diags) = channel_cells(c);
    assert_eq!(cells[3], "off");
    let d = by_code(&diags, Code::DataNotWritten);
    assert_eq!(d.len(), 1);
    assert_eq!(d[0].severity, Severity::Info);
    assert_eq!(d[0].location.item.as_ref().unwrap().name, "A");
    let change = d[0].change.as_ref().unwrap();
    assert_eq!(
        (change.before.as_str(), change.after.as_str()),
        ("147.12 MHz", "none")
    );
    // Nothing is lost (so nothing is reported) when TX equals RX.
    let mut same = fm_channel("b", "B", "146.52");
    same.rx_only = true;
    assert!(channel_cells(same).1.is_empty());
}

#[test]
fn semicolon_file_that_starts_with_a_comment_is_read() {
    let text = "# exported by someone\nLocation;Name;Frequency;Duplex;Offset\n0;A;146,940000;-;0,600000\n1;B;bad;;\n";
    let files = csv_package(text);
    assert_eq!(driver().detect(&files), Detection::Certain);
    let (cp, diags) = parse_ok(&files);
    assert_eq!(cp.channels.len(), 1);
    assert_eq!(cp.channels[0].tx_frequency, mhz("146.34"));
    // Read with ';' (not as one column): only the optional columns are missing, as information.
    let missing = by_code(&diags, Code::MissingColumn);
    assert!(
        missing.iter().all(|d| d.severity == Severity::Info),
        "{diags:?}"
    );
    // Rows keep their line numbers in the file (comment = line 1, header = line 2).
    assert_eq!(cp.channels[0].provenance.as_ref().unwrap().line, 3);
    assert_eq!(
        by_code(&diags, Code::RecordSkipped)[0].location.line,
        Some(4)
    );
}
