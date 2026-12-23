//! Tests of the MOTOTRBO CPS 16 driver (`mototrbo_cps16`) against the decrypted XPR 7550
//! codeplug in `fixtures/motorola_xpr7550/` (CPS 16, codeplug version 14.00.13) and against
//! edited copies of it.

// Integration tests are outside `cfg(test)`, so clippy.toml's allowances do not apply.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use plungle_core::diagnostics::{Code, Diagnostic, Diagnostics, Fatal, Severity};
use plungle_core::drivers::{self, Detection, Driver, GenerateOptions, ParseOptions};
use plungle_core::model::{CallType, Channel, Codeplug, DmrSettings, Id, Mode, TxPermit};
use plungle_core::package::FileSet;
use plungle_core::values::{CtcssTone, DcsCode, Frequency, Power, Timeout, Timeslot, Tone};

const FIXTURE_DIR: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/motorola_xpr7550"
);
const XML: &str = "basic.ctb.xml";

fn driver() -> &'static dyn Driver {
    drivers::find("mototrbo_cps16").expect("driver is registered")
}

fn fixture_text() -> String {
    std::fs::read_to_string(format!("{FIXTURE_DIR}/{XML}")).unwrap()
}

fn files_with(name: &str, text: &str) -> FileSet {
    let mut files = FileSet::new();
    files.put(name, text.as_bytes().to_vec());
    files
}

fn parse_text(text: &str) -> (Result<Codeplug, Fatal>, Diagnostics) {
    let mut diags = Diagnostics::new();
    let result = driver().parse(&files_with(XML, text), &ParseOptions::default(), &mut diags);
    (result, diags)
}

fn parse_fixture() -> (Codeplug, Diagnostics) {
    let (result, diags) = parse_text(&fixture_text());
    (result.unwrap(), diags)
}

fn channel<'a>(codeplug: &'a Codeplug, name: &str) -> &'a Channel {
    codeplug
        .channels
        .iter()
        .find(|c| c.name == name)
        .unwrap_or_else(|| panic!("no channel {name}"))
}

fn names(codeplug: &Codeplug, ids: &[Id]) -> Vec<String> {
    ids.iter()
        .map(|id| codeplug.channel(id).unwrap().name.clone())
        .collect()
}

fn codes(diags: &Diagnostics) -> Vec<&'static str> {
    diags
        .iter()
        .filter(|d| d.severity > Severity::Info)
        .map(|d| d.code.id())
        .collect()
}

#[test]
fn detects_decrypted_and_encrypted_files() {
    let xml = files_with(XML, &fixture_text());
    assert_eq!(driver().detect(&xml), Detection::Certain);
    let ctb = std::fs::read(format!("{FIXTURE_DIR}/basic.ctb")).unwrap();
    let mut encrypted = FileSet::new();
    encrypted.put("basic.ctb", ctb);
    assert_eq!(driver().detect(&encrypted), Detection::Likely);
    for other in drivers::all()
        .iter()
        .filter(|d| d.info().id != "mototrbo_cps16")
    {
        assert!(
            other.detect(&xml) < Detection::Likely,
            "{} claims the MOTOTRBO XML",
            other.info().id
        );
    }
}

#[test]
fn encrypted_file_is_refused_with_an_explanation() {
    let mut files = FileSet::new();
    files.put(
        "basic.ctb",
        std::fs::read(format!("{FIXTURE_DIR}/basic.ctb")).unwrap(),
    );
    let mut diags = Diagnostics::new();
    let fatal = driver()
        .parse(&files, &ParseOptions::default(), &mut diags)
        .unwrap_err();
    assert_eq!(fatal.0.code, Code::WrongFormat);
    assert!(fatal.0.message.contains("encrypted"), "{}", fatal.0.message);
    assert!(fatal.0.help.is_some());
}

#[test]
fn fixture_reads_without_warnings() {
    let (codeplug, diags) = parse_fixture();
    assert!(codes(&diags).is_empty(), "{diags:?}");
    let counts = codeplug.counts();
    assert_eq!(counts.channels, 17);
    // The "Channel Pool" is not a zone: its channel ("In Pool") is in no zone.
    assert_eq!(counts.zones, 2);
    assert_eq!(counts.scan_lists, 2);
    assert_eq!(counts.talkgroups, 13);
    assert_eq!(counts.talkgroup_lists, 3);
    assert_eq!(codeplug.radio_ids.len(), 1);
    assert_eq!(codeplug.radio_ids[0].name, "RadioName");
    assert_eq!(codeplug.radio_ids[0].number.value(), 8765);
    // Document order (the CPS's order), not ListID order: "20K Simplex" has ListID 22.
    let first: Vec<&str> = codeplug
        .channels
        .iter()
        .take(3)
        .map(|c| c.name.as_str())
        .collect();
    assert_eq!(first, ["UHF Simplex", "20K Simplex", "12K5 Simplex"]);
    assert!(codeplug.channels.iter().all(|c| c.provenance.is_some()));
}

#[test]
fn analog_channel_settings() {
    let (codeplug, _) = parse_fixture();
    let simplex = channel(&codeplug, "UHF Simplex");
    assert_eq!(simplex.rx_frequency, Frequency::from_khz(446_000));
    assert_eq!(simplex.power, Power::watts(4), "UHF high power");
    assert_eq!(simplex.tx_timeout, Timeout::Seconds(60));
    assert_eq!(simplex.tx_permit, TxPermit::Always);
    let Mode::Fm(fm) = &simplex.mode else {
        panic!("not FM")
    };
    assert_eq!(fm.bandwidth, Frequency::from_hz(25_000));
    assert_eq!((fm.rx_tone, fm.tx_tone), (None, None));

    assert_eq!(channel(&codeplug, "Power Low").power, Power::watts(1));
    assert_eq!(channel(&codeplug, "TOT Infinity").tx_timeout, Timeout::Off);
    assert_eq!(
        channel(&codeplug, "Channel Free").tx_permit,
        TxPermit::ChannelFree
    );
    assert!(channel(&codeplug, "RX Only").rx_only);
    let tight = channel(&codeplug, "Squelch Tight");
    // Not in the model: kept as the CPS wrote it, for writing back.
    assert_eq!(
        tight.extras["mototrbo_cps16"]["CP_SQCHSET"],
        r#"<CP_SQCHSET Applicable="Enabled" ListID="*">TIGHT</CP_SQCHSET>"#
    );
    let Mode::Fm(fm) = &channel(&codeplug, "20K Simplex").mode else {
        panic!("not FM")
    };
    assert_eq!(fm.bandwidth, Frequency::from_hz(20_000));

    let tpl = channel(&codeplug, "TPL 254.1 > 67.0");
    assert_eq!(tpl.tx_frequency, Frequency::from_khz(442_050));
    let Mode::Fm(fm) = &tpl.mode else {
        panic!("not FM")
    };
    assert_eq!(fm.tx_tone.unwrap().to_string(), "254.1 Hz");
    assert_eq!(fm.rx_tone.unwrap().to_string(), "67.0 Hz");
    let Mode::Fm(fm) = &channel(&codeplug, "DPL 777I > 023N").mode else {
        panic!("not FM")
    };
    assert_eq!(
        fm.tx_tone,
        Some(Tone::Dcs(DcsCode::parse("D777I").unwrap()))
    );
    assert_eq!(
        fm.rx_tone,
        Some(Tone::Dcs(DcsCode::parse("D023N").unwrap()))
    );
}

#[test]
fn dmr_channels_contacts_and_lists() {
    let (codeplug, _) = parse_fixture();
    let dmr = |name: &str| match &channel(&codeplug, name).mode {
        Mode::Dmr(d) => d.clone(),
        _ => panic!("{name} is not DMR"),
    };
    let tg_name = |id: &Option<Id>| {
        id.as_ref()
            .map(|id| codeplug.talkgroup(id).unwrap().name.clone())
    };

    let s2 = dmr("DMR S2 CC15");
    assert_eq!((s2.timeslot, s2.color_code.value()), (Timeslot::Two, 15));
    assert_eq!(tg_name(&s2.talkgroup).as_deref(), Some("LOCAL 9"));
    // The reference's `Alias` attribute says "LOCAL 2" (stale); the id points at "700 Wide".
    assert_eq!(
        tg_name(&dmr("RMH Wide").talkgroup).as_deref(),
        Some("700 Wide")
    );
    let local = channel(&codeplug, "Local CCFree");
    assert_eq!(local.tx_permit, TxPermit::DifferentColorCode);
    let Mode::Dmr(d) = &local.mode else { panic!() };
    assert_eq!(d.talkgroup, None);
    assert_eq!(d.talkgroup_list.as_ref().map(Id::as_str), Some("local"));

    let all_call = codeplug
        .talkgroups
        .iter()
        .find(|t| t.name == "ALL CALL")
        .unwrap();
    assert_eq!(all_call.call_type, CallType::AllCall);
    let private = codeplug
        .talkgroups
        .iter()
        .find(|t| t.name == "PVT777 Tone")
        .unwrap();
    assert_eq!(
        (private.call_type, private.number.value()),
        (CallType::Private, 777)
    );

    let rmham = &codeplug.talkgroup_lists[0];
    assert_eq!(rmham.name, "RMHAM");
    let members: Vec<String> = rmham
        .talkgroups
        .iter()
        .map(|id| codeplug.talkgroup(id).unwrap().name.clone())
        .collect();
    assert_eq!(
        members,
        [
            "700 Wide",
            "720 Central",
            "721 NoCO",
            "722 FoCo",
            "723 Boulder"
        ]
    );

    assert_eq!(codeplug.zones[1].name, "Digital Zone");
    assert_eq!(
        names(&codeplug, &codeplug.zones[1].channels),
        [
            "DMR S1 CC0",
            "DMR S2 CC15",
            "RMH Wide",
            "BM WW",
            "Local CCFree"
        ]
    );
    assert_eq!(codeplug.scan_lists[0].name, "Analog Scan");
    assert_eq!(codeplug.scan_lists[0].channels.len(), 11);
}

#[test]
fn unverified_version_warns() {
    let text = fixture_text().replacen("VERSION=\"14.00.13\"", "VERSION=\"15.00.01\"", 1);
    let (result, diags) = parse_text(&text);
    assert!(result.is_ok());
    assert_eq!(codes(&diags), ["P0008"]);
}

#[test]
fn character_reference_to_ffff_is_tolerated() {
    let text = fixture_text().replacen(
        "<RC_RADIOALIAS Applicable=\"Enabled\" ListID=\"0\">RadioName",
        "<RC_RADIOALIAS Applicable=\"Enabled\" ListID=\"0\">Radio&#65535;Name",
        1,
    );
    let (result, _) = parse_text(&text);
    assert_eq!(result.unwrap().radio_ids[0].name, "Radio\u{fffd}Name");
}

#[test]
fn unreadable_values_fall_back_to_safe_ones() {
    let text = fixture_text()
        .replacen(">442.050000</CP_TXFREQ>", ">oops</CP_TXFREQ>", 1)
        .replacen(
            ">ONCHNNLFREE</CP_TXINHXPLEN>",
            ">CRRCTPL</CP_TXINHXPLEN>",
            1,
        );
    let (result, diags) = parse_text(&text);
    let codeplug = result.unwrap();
    let tpl = channel(&codeplug, "TPL 254.1 > 67.0");
    assert!(
        tpl.rx_only,
        "a bad TX frequency makes the channel receive only"
    );
    let altered = codeplug
        .channels
        .iter()
        .find(|c| {
            c.extras
                .get("mototrbo_cps16")
                .is_some_and(|e| e.contains_key("CP_TXINHXPLEN"))
        })
        .unwrap();
    assert_eq!(altered.tx_permit, TxPermit::ChannelFree);
    assert_eq!(codes(&diags), ["P0004", "P0004"]);
}

#[test]
fn damaged_files_never_panic() {
    let text = fixture_text();
    // Cut the document at many places (always on a character boundary).
    for len in (0..text.len()).step_by(7919) {
        let cut: String = text.chars().take(len).collect();
        let _ = parse_text(&cut);
    }
    // Blank out each kind of modeled value in turn.
    for element in [
        "CP_PERSTYPE",
        "CP_RXFREQ",
        "CP_TXPWR",
        "CP_TOT",
        "CP_CHNLBWDTH",
        "CP_XSQCHTY",
        "CP_RXTPLFREQ",
        "CP_TXTDPLCD",
        "CP_SLTASSGMNT",
        "CP_COLORCODE",
        "CP_UKPPERSID",
        "CP_TGLISTITID",
        "DU_CALLTYPE",
        "DU_CALLLSTID",
        "RXTG_DGUCLCOMPID",
        "ZP_PERSITID",
        "ZP_ZONETYPE",
        "SP_CNVPERCOMPID",
        "RC_SUBSCRIBERID",
    ] {
        let open = format!("<{element} ");
        let damaged: String = text
            .lines()
            .map(|line| {
                if line.trim_start().starts_with(&open) {
                    let start = line.find('>').unwrap() + 1;
                    let end = line.rfind("</").unwrap_or(line.len());
                    format!("{}99999x{}", &line[..start], &line[end..])
                } else {
                    line.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let (result, _) = parse_text(&damaged);
        assert!(result.is_ok(), "{element}");
    }
}

fn generate(codeplug: &Codeplug) -> (String, Diagnostics) {
    let mut diags = Diagnostics::new();
    let files = driver()
        .generate(codeplug, &GenerateOptions::default(), &mut diags)
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(files.len(), 1);
    let file = files.iter().next().unwrap();
    assert_eq!(file.path, "codeplug.ctb.xml");
    (String::from_utf8(file.bytes.clone()).unwrap(), diags)
}

fn with_code(diags: &Diagnostics, code: Code) -> Vec<&Diagnostic> {
    diags.iter().filter(|d| d.code == code).collect()
}

fn dmr(channel: &Channel) -> &DmrSettings {
    match &channel.mode {
        Mode::Dmr(d) => d,
        _ => panic!("{} is not DMR", channel.name),
    }
}

/// The lines of `a` not in `b`, in order (a rough diff for assertions).
fn lines_not_in(a: &str, b: &str) -> Vec<String> {
    let theirs: std::collections::HashSet<&str> = b.lines().collect();
    a.lines()
        .filter(|l| !theirs.contains(l))
        .map(|l| l.trim().to_string())
        .collect()
}

#[test]
fn round_trip_is_exact() {
    let (codeplug, _) = parse_fixture();
    let (text, diags) = generate(&codeplug);
    assert!(codes(&diags).is_empty(), "{diags:?}");
    assert!(diags.is_empty(), "{diags:?}");
    assert!(
        text == fixture_text(),
        "the written codeplug differs from the one read"
    );

    // Also through plungle JSON, as the web page and the CLI do it.
    let json = plungle_core::json::write(&codeplug).unwrap();
    let again = plungle_core::json::read("codeplug.json", &json, &mut Diagnostics::new()).unwrap();
    assert!(generate(&again).0 == fixture_text());
}

#[test]
fn edits_are_written_and_everything_else_is_kept() {
    let (mut codeplug, _) = parse_fixture();
    let original = fixture_text();
    let simplex = codeplug
        .channels
        .iter_mut()
        .find(|c| c.name == "UHF Simplex")
        .unwrap();
    simplex.name = "Ren & <amed>".to_string();
    simplex.power = Power::watts(1);
    let Mode::Fm(fm) = &mut simplex.mode else {
        panic!()
    };
    fm.rx_tone = Some(Tone::Ctcss(CtcssTone::parse_hz("100.0").unwrap()));
    // A new channel (no kept settings) in the analog zone.
    let mut new = channel(&codeplug, "Power Low").clone();
    new.id = Id::new("new");
    new.name = "New".to_string();
    new.rx_frequency = Frequency::from_khz(446_500);
    new.tx_frequency = Frequency::from_khz(441_500);
    new.extras.clear();
    codeplug.channels.push(new);
    codeplug.zones[0].channels.push(Id::new("new"));
    // Delete the first contact: the One Touch Call buttons refer to it.
    let first = codeplug.talkgroups.remove(0);
    assert_eq!(first.name, "700 Wide");

    let (text, diags) = generate(&codeplug);
    let changed = lines_not_in(&text, &original);
    assert!(changed.contains(&r#"<CP_CNVPERSALIAS Applicable="Enabled" ListID="2">Ren &amp; &lt;amed&gt;</CP_CNVPERSALIAS>"#.to_string()), "{changed:#?}");
    assert!(
        changed.contains(
            &r#"<CP_TXPWR Applicable="Enabled" ListID="2">LOWPWR</CP_TXPWR>"#.to_string()
        )
    );
    assert!(
        changed.contains(
            &r#"<CP_XSQCHTY Applicable="Enabled" ListID="2">TPL</CP_XSQCHTY>"#.to_string()
        )
    );
    assert!(changed.contains(
        &r#"<CP_RXTPLCODE Applicable="Enabled" ListID="2">STR_1Z</CP_RXTPLCODE>"#.to_string()
    ));
    assert!(
        changed.contains(
            &r#"<CP_UNMUTETYPE Applicable="Enabled" ListID="2">STDUNMUTESTDMUTE</CP_UNMUTETYPE>"#
                .to_string()
        )
    );
    // The new channel gets the lowest free ListID (16), a repeater channel's settings, and a
    // zone member.
    assert!(
        changed.contains(&r#"<CNV_PER_CMP_TYPE Applicable="Enabled" ListID="16">"#.to_string())
    );
    assert!(changed.contains(
        &r#"<CP_TALKAROUNDEN Applicable="Enabled" ListID="16">0</CP_TALKAROUNDEN>"#.to_string()
    ));
    assert!(changed.contains(&r#"<ZP_PERSIT TypeID="CNV_PER_CMP_TYPE" Applicable="Enabled" ListID="0" ListLetID="16">16</ZP_PERSIT>"#.to_string()));
    // Settings outside the records plungle writes are unchanged, except the references to the
    // deleted contact.
    let otc: Vec<&String> = changed.iter().filter(|l| l.starts_with("<OTC_")).collect();
    assert_eq!(otc.len(), 12, "{otc:#?}");
    assert!(otc.iter().all(|l| l.contains(">1<")));
    let remapped = with_code(&diags, Code::ValueChanged);
    assert_eq!(remapped.len(), 1, "{diags:?}");
    assert!(remapped[0].message.contains("One Touch Call"));
    // ... and its uses in a channel and an RX group list.
    assert_eq!(
        with_code(&diags, Code::ReferenceDropped).len(),
        2,
        "{diags:?}"
    );

    // Read back.
    let (back, diags) = parse_text(&text);
    let back = back.unwrap();
    assert!(codes(&diags).is_empty(), "{diags:?}");
    assert_eq!(back.counts().channels, 18);
    assert_eq!(back.counts().talkgroups, 12);
    assert_eq!(names(&back, &back.zones[0].channels).last().unwrap(), "New");
    let renamed = channel(&back, "Ren & <amed>");
    assert_eq!(renamed.power, Power::watts(1));
    let new = channel(&back, "New");
    assert_eq!(
        (new.rx_frequency, new.tx_frequency),
        (Frequency::from_khz(446_500), Frequency::from_khz(441_500))
    );
    assert_eq!(dmr(channel(&back, "RMH Wide")).talkgroup, None);
    // Written again unchanged, it stays the same.
    assert!(generate(&back).0 == text);
}

#[test]
fn writes_another_radios_codeplug_into_the_sample() {
    let source = common::import_fixture(common::RMHAM);
    let (text, diags) = generate(&source);
    let sample = with_code(&diags, Code::DefaultApplied);
    assert!(
        sample.iter().any(|d| d.message.contains("sample codeplug")),
        "{diags:?}"
    );
    // The sample is a UHF radio (403-512 MHz): VHF channels are left out.
    let uhf: Vec<&Channel> = source
        .channels
        .iter()
        .filter(|c| {
            let band = Frequency::from_mhz(403)..=Frequency::from_mhz(512);
            band.contains(&c.rx_frequency)
                && (c.rx_only || band.contains(&c.tx_frequency))
                && !matches!(c.mode, Mode::Am(_))
        })
        .collect();
    let dropped = with_code(&diags, Code::ItemDropped);
    assert!(!dropped.is_empty());
    let (back, read_diags) = parse_text(&text);
    let back = back.unwrap();
    assert!(codes(&read_diags).is_empty(), "{read_diags:?}");
    assert_eq!(back.channels.len(), uhf.len().min(1000));
    assert_eq!(back.talkgroups.len(), source.talkgroups.len().min(1000));
    for (written, read) in uhf.iter().zip(&back.channels) {
        assert_eq!(read.rx_frequency, written.rx_frequency, "{}", written.name);
        assert_eq!(read.tx_frequency, written.tx_frequency, "{}", written.name);
        assert_eq!(read.rx_only, written.rx_only, "{}", written.name);
    }
    // The sample's own channels, contacts and lists are gone; its pool holds the channels
    // in no zone.
    assert!(!text.contains(">UHF Simplex<"));
    assert!(!text.contains(">700 Wide<"));
    // Writing it again gives the same document.
    let again = generate(&back).0;
    if again != text {
        let a = lines_not_in(&again, &text);
        let b = lines_not_in(&text, &again);
        panic!(
            "{:#?}\n----\n{:#?}",
            &a[..a.len().min(20)],
            &b[..b.len().min(20)]
        );
    }
}

#[test]
fn unusable_kept_values_are_reported() {
    let (mut codeplug, _) = parse_fixture();
    let kept = codeplug.channels[0]
        .extras
        .get_mut("mototrbo_cps16")
        .unwrap();
    kept.insert(
        "CP_USELD".to_string(),
        "<CP_USELD>on & off</CP_USELD>".to_string(),
    );
    kept.insert("CP_TXDEV".to_string(), "<CP_OTHER>1</CP_OTHER>".to_string());
    let (text, diags) = generate(&codeplug);
    let notes = with_code(&diags, Code::DataNotWritten);
    assert_eq!(notes.len(), 1, "{diags:?}");
    assert!(notes[0].message.contains("CP_USELD") && notes[0].message.contains("CP_TXDEV"));
    assert!(text.contains(r#"<CP_USELD Applicable="Enabled" ListID="2">ON</CP_USELD>"#));
}

#[test]
fn unverified_versions_are_not_written() {
    let text = fixture_text().replacen("VERSION=\"14.00.13\"", "VERSION=\"15.00.00\"", 1);
    let (codeplug, _) = parse_text(&text);
    let mut diags = Diagnostics::new();
    let fatal = driver()
        .generate(&codeplug.unwrap(), &GenerateOptions::default(), &mut diags)
        .unwrap_err();
    assert!(fatal.0.message.contains("15.00.00"), "{}", fatal.0.message);
}

#[test]
fn values_the_radio_lacks_are_changed_safely_and_reported() {
    let (mut codeplug, _) = parse_fixture();
    let c = codeplug
        .channels
        .iter_mut()
        .find(|c| c.name == "Power Low")
        .unwrap();
    c.power = Power::watts(3);
    c.tx_timeout = Timeout::Seconds(100);
    let Mode::Fm(fm) = &mut c.mode else { panic!() };
    fm.tx_tone = Some(Tone::Ctcss(CtcssTone::parse_hz("159.8").unwrap()));
    let mut vhf = c.clone();
    vhf.id = Id::new("vhf");
    vhf.rx_frequency = Frequency::from_khz(146_520);
    vhf.tx_frequency = Frequency::from_khz(146_520);
    codeplug.channels.push(vhf);
    let (text, diags) = generate(&codeplug);
    let changes: Vec<(&str, &str)> = with_code(&diags, Code::ValueChanged)
        .iter()
        .map(|d| {
            let change = d.change.as_ref().unwrap();
            (change.before.as_str(), change.after.as_str())
        })
        .collect();
    assert_eq!(
        changes,
        [("159.8 Hz", "none"), ("3 W", "1 W"), ("100 s", "90 s")]
    );
    assert_eq!(with_code(&diags, Code::ItemDropped).len(), 1);
    assert!(text.contains(r#"<CP_TOT Applicable="Enabled" ListID="4">90</CP_TOT>"#));
    assert!(text.contains(r#"<CP_TXSQCHTY Applicable="Enabled" ListID="4">CSQ</CP_TXSQCHTY>"#));
}
