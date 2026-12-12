//! Bandplans: named frequency bands used to validate channels.
//!
//! The default US bandplan is compiled in (`bandplan/us.json`) and can't fail to load. Users can
//! supply their own file, which is checked with diagnostics before use.
//!
//! # File format (`plungle_bandplan` version 1)
//!
//! A JSON object. Frequencies are text in MHz so they are exact and easy to edit; any number of
//! decimals up to 6 (1 Hz) is accepted. Unknown fields are rejected, so typos are caught.
//!
//! ```json
//! {
//!   "plungle_bandplan": 1,
//!   "name": "My club plan",
//!   "description": "optional",
//!   "source": "optional: where the numbers come from",
//!   "bands": [
//!     {
//!       "name": "Amateur 2m",
//!       "service": "amateur",
//!       "ranges": [{ "low_mhz": "144.000", "high_mhz": "148.000" }],
//!       "repeater_offsets_mhz": ["0.600"],
//!       "source": "47 CFR 97.301"
//!     }
//!   ]
//! }
//! ```
//!
//! * `service` is one of `amateur`, `murs`, `frs`, `gmrs`, `other`. It decides which warnings a
//!   transmit channel gets: anything but `amateur` is reported as "transmit outside amateur
//!   bands".
//! * `ranges` are inclusive. `low_mhz` equal to `high_mhz` is allowed and means a single
//!   frequency (MURS has five separate channels).
//! * `repeater_offsets_mhz` (optional) lists the usual repeater offsets, as positive numbers. A
//!   channel in this band whose transmit and receive frequencies differ by anything else is
//!   reported as an unusual offset. Leave it out to skip that check.
//! * Bands should not overlap. Where two services genuinely share frequencies (FRS and GMRS),
//!   use one band, as the built-in plan does, so offsets and crossband checks still work.

use serde::{Deserialize, Serialize};

use crate::diagnostics::{Code, Diagnostic, Diagnostics, Fatal, ItemKind};
use crate::values::Frequency;

/// Version of the bandplan JSON schema written by this build.
pub const BANDPLAN_FORMAT_VERSION: u32 = 1;

/// The built-in US bandplan, checked by a unit test.
const DEFAULT_US_JSON: &str = include_str!("bandplan/us.json");

/// The radio service a band belongs to (decides which validation rules apply).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Service {
    Amateur,
    Murs,
    Frs,
    Gmrs,
    /// Anything else (marine, aviation, public safety, broadcast, ...): receive only for most users.
    Other,
}

/// A range of frequencies, both ends included. `low == high` is a single frequency.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BandRange {
    #[serde(rename = "low_mhz", with = "mhz")]
    pub low: Frequency,
    #[serde(rename = "high_mhz", with = "mhz")]
    pub high: Frequency,
}

impl BandRange {
    pub fn contains(&self, frequency: Frequency) -> bool {
        self.low <= frequency && frequency <= self.high
    }

    /// The frequencies both ranges contain, if any.
    fn overlap(&self, other: &BandRange) -> Option<BandRange> {
        let low = self.low.max(other.low);
        let high = self.high.min(other.high);
        (low <= high).then_some(BandRange { low, high })
    }
}

/// One band: one or more frequency ranges with the same rules.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Band {
    pub name: String,
    pub service: Service,
    /// Inclusive ranges, low to high.
    pub ranges: Vec<BandRange>,
    /// Usual repeater offsets (absolute values). Empty: no repeaters / not checked.
    #[serde(
        default,
        rename = "repeater_offsets_mhz",
        with = "mhz_list",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub repeater_offsets: Vec<Frequency>,
    /// Where the band edges come from (regulation section, URL).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

impl Band {
    pub fn contains(&self, frequency: Frequency) -> bool {
        self.ranges.iter().any(|r| r.contains(frequency))
    }
}

/// A set of bands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bandplan {
    pub plungle_bandplan: u32,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Where the plan as a whole comes from (shown with validation results).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub bands: Vec<Band>,
}

impl Bandplan {
    /// The built-in US bandplan. It can't fail: a unit test proves the embedded file is valid,
    /// and in the (impossible) case that it isn't, this returns an empty plan rather than panic.
    pub fn default_us() -> Bandplan {
        let mut diags = Diagnostics::new();
        Bandplan::parse("us.json", DEFAULT_US_JSON.as_bytes(), &mut diags).unwrap_or_else(|_| {
            Bandplan {
                plungle_bandplan: BANDPLAN_FORMAT_VERSION,
                name: "United States (built-in plan failed to load)".to_string(),
                description: None,
                source: None,
                bands: Vec::new(),
            }
        })
    }

    /// Parses and checks a user-supplied bandplan file. Problems are reported in `diags`; a file
    /// that can't be used returns `Err` (the caller keeps the previous bandplan). A file with
    /// only warnings (overlapping bands) is usable.
    pub fn parse(file: &str, bytes: &[u8], diags: &mut Diagnostics) -> Result<Bandplan, Fatal> {
        // Editors on Windows sometimes add a UTF-8 byte order mark, which JSON doesn't allow.
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);

        // Read just the version first: a newer file may have fields this version doesn't know,
        // which would otherwise be reported as a confusing "unknown field" error.
        #[derive(Deserialize)]
        struct VersionOnly {
            plungle_bandplan: u64,
        }
        let probe: VersionOnly = serde_json::from_slice(bytes).map_err(|e| json_error(file, &e))?;
        if probe.plungle_bandplan > u64::from(BANDPLAN_FORMAT_VERSION) {
            return Err(Diagnostic::new(
                Code::BandplanTooNew,
                format!(
                    "this bandplan was written by a newer plungle (format {}; this version reads up to {BANDPLAN_FORMAT_VERSION})",
                    probe.plungle_bandplan
                ),
            )
            .file(file)
            .help("Use the latest version of plungle, or the default bandplan as a starting point.")
            .into());
        }
        if probe.plungle_bandplan == 0 {
            return Err(Diagnostic::new(
                Code::BandplanInvalid,
                "\"plungle_bandplan\" must be 1 or higher",
            )
            .file(file)
            .into());
        }

        let plan: Bandplan = serde_json::from_slice(bytes).map_err(|e| json_error(file, &e))?;

        let mut found = Diagnostics::new();
        check_bands(file, &plan, &mut found);
        let errors = found.count(crate::diagnostics::Severity::Error);
        diags.extend(found);
        if errors > 0 {
            let problems = if errors == 1 {
                "1 problem".to_string()
            } else {
                format!("{errors} problems")
            };
            return Err(Diagnostic::new(
                Code::BandplanInvalid,
                format!("the bandplan has {problems} and was not used"),
            )
            .file(file)
            .help("Fix the errors listed above and load the file again; the previous bandplan stays in use.")
            .into());
        }
        Ok(plan)
    }

    /// Pretty JSON for download/editing.
    pub fn to_json(&self) -> String {
        let mut json = serde_json::to_string_pretty(self).unwrap_or_default();
        if !json.is_empty() {
            json.push('\n');
        }
        json
    }

    /// The band containing `frequency`, if any. If bands overlap, the first one listed wins.
    pub fn band_for(&self, frequency: Frequency) -> Option<&Band> {
        self.bands.iter().find(|b| b.contains(frequency))
    }
}

/// Turns a JSON syntax or schema error into a fatal diagnostic with its line number.
fn json_error(file: &str, error: &serde_json::Error) -> Fatal {
    Diagnostic::new(
        Code::BandplanInvalid,
        format!("the bandplan file is not valid: {error}"),
    )
    .file(file)
    .line(error.line() as u64)
    .help("Compare with the default bandplan (download it from settings); frequencies are text in MHz, like \"146.520\".")
    .into()
}

/// Checks a parsed plan: empty names, empty or backwards ranges (errors) and overlapping bands
/// (warnings).
fn check_bands(file: &str, plan: &Bandplan, diags: &mut Diagnostics) {
    if plan.bands.len() > MAX_BANDS {
        diags.push(
            Diagnostic::new(
                Code::BandplanInvalid,
                format!(
                    "the bandplan has {} bands; plungle accepts at most {MAX_BANDS}",
                    plan.bands.len()
                ),
            )
            .file(file)
            .help("Merge bands that belong to the same service, or remove unused ones."),
        );
        return;
    }

    // Bands whose ranges are all fine; only these take part in the overlap check.
    let mut sound: Vec<&Band> = Vec::new();

    for (index, band) in plan.bands.iter().enumerate() {
        let shown = if band.name.trim().is_empty() {
            format!("band number {}", index + 1)
        } else {
            format!("band \"{}\"", band.name)
        };
        let item = |d: Diagnostic| {
            d.file(file)
                .item(ItemKind::Band, band.name.as_str(), band.name.as_str())
        };
        let mut sound_band = true;

        if band.name.trim().is_empty() {
            diags.push(item(
                Diagnostic::new(Code::BandplanInvalid, format!("{shown} has no name"))
                    .field("name")
                    .help("Give every band a name; it is shown in validation messages."),
            ));
            sound_band = false;
        }
        if band.ranges.is_empty() {
            diags.push(item(
                Diagnostic::new(
                    Code::BandRangeInvalid,
                    format!("{shown} has no frequency ranges"),
                )
                .field("ranges")
                .help("Add at least one range, or remove the band."),
            ));
            sound_band = false;
        }
        for range in &band.ranges {
            if range.low > range.high {
                diags.push(item(
                    Diagnostic::new(
                        Code::BandRangeInvalid,
                        format!(
                            "{shown} has a range that runs backwards: {} to {}",
                            range.low, range.high
                        ),
                    )
                    .field("ranges")
                    .help("Swap \"low_mhz\" and \"high_mhz\" so the low edge comes first."),
                ));
                sound_band = false;
            } else if range.low.hz() == 0 {
                diags.push(item(
                    Diagnostic::new(
                        Code::BandRangeInvalid,
                        format!("{shown} has a range that starts at 0 Hz"),
                    )
                    .field("ranges")
                    .help("Use the real lower band edge."),
                ));
                sound_band = false;
            }
        }
        if band.repeater_offsets.iter().any(|o| o.hz() == 0) {
            diags.push(item(
                Diagnostic::new(
                    Code::BandplanInvalid,
                    format!("{shown} lists a repeater offset of 0"),
                )
                .field("repeater_offsets_mhz")
                .help("List real offsets such as \"0.600\", or leave the list out."),
            ));
        }
        if sound_band {
            sound.push(band);
        }
    }

    // Report each overlapping pair of bands once, with the first frequencies they share. The
    // number of reports is capped: a plan with many duplicated bands would otherwise produce
    // millions of warnings (the check is quadratic in the number of bands, which is bounded by
    // MAX_BANDS).
    let mut overlaps = 0usize;
    for (i, first) in sound.iter().enumerate() {
        for second in sound.iter().skip(i + 1) {
            let shared = first
                .ranges
                .iter()
                .flat_map(|a| second.ranges.iter().filter_map(|b| a.overlap(b)))
                .next();
            if let Some(shared) = shared {
                overlaps += 1;
                if overlaps > MAX_OVERLAP_REPORTS {
                    continue;
                }
                let where_ = if shared.low == shared.high {
                    format!("at {}", shared.low)
                } else {
                    format!("from {} to {}", shared.low, shared.high)
                };
                diags.push(
                    Diagnostic::new(
                        Code::BandOverlap,
                        format!(
                            "bands \"{}\" and \"{}\" overlap {where_}",
                            first.name, second.name
                        ),
                    )
                    .file(file)
                    .item(ItemKind::Band, first.name.as_str(), first.name.as_str())
                    .field("ranges")
                    .help("Frequencies in the overlap are treated as belonging to the band listed first. Narrow one of the ranges, or merge the bands if they are really one service."),
                );
            }
        }
    }
    if overlaps > MAX_OVERLAP_REPORTS {
        diags.push(
            Diagnostic::new(
                Code::BandOverlap,
                format!(
                    "{} more pairs of bands overlap (only the first {MAX_OVERLAP_REPORTS} are listed)",
                    overlaps - MAX_OVERLAP_REPORTS
                ),
            )
            .file(file)
            .field("ranges"),
        );
    }
}

/// At most this many overlap warnings are listed individually.
const MAX_OVERLAP_REPORTS: usize = 20;

/// A bandplan with more bands than this is rejected (real plans have a few dozen).
pub const MAX_BANDS: usize = 1_000;

/// Writes a frequency as MHz text with 3 to 6 decimals, the fewest that are exact.
fn format_mhz(frequency: Frequency) -> String {
    let decimals = (3..=6)
        .find(|d| frequency.fits_mhz_decimals(*d))
        .unwrap_or(6);
    frequency.format_mhz(decimals)
}

/// serde adapter: a `Frequency` as MHz text ("146.520").
mod mhz {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    use crate::values::Frequency;

    pub fn serialize<S: Serializer>(value: &Frequency, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&super::format_mhz(*value))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Frequency, D::Error> {
        let text = String::deserialize(deserializer)?;
        Frequency::parse_mhz(&text).map_err(D::Error::custom)
    }
}

/// serde adapter: a list of `Frequency` as a list of MHz text.
mod mhz_list {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    use crate::values::Frequency;

    pub fn serialize<S: Serializer>(
        values: &[Frequency],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(values.iter().map(|v| super::format_mhz(*v)))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<Frequency>, D::Error> {
        let texts = Vec::<String>::deserialize(deserializer)?;
        texts
            .iter()
            .map(|t| Frequency::parse_mhz(t).map_err(D::Error::custom))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostics::Severity;

    fn mhz(text: &str) -> Frequency {
        Frequency::parse_mhz(text).unwrap()
    }

    fn band_name(plan: &Bandplan, freq: &str) -> Option<String> {
        plan.band_for(mhz(freq)).map(|b| b.name.clone())
    }

    /// Wraps band JSON in a minimal plan.
    fn plan_json(bands: &str) -> String {
        format!(r#"{{"plungle_bandplan": 1, "name": "Test", "bands": [{bands}]}}"#)
    }

    fn band_json(name: &str, low: &str, high: &str) -> String {
        format!(
            r#"{{"name": "{name}", "service": "amateur", "ranges": [{{"low_mhz": "{low}", "high_mhz": "{high}"}}]}}"#
        )
    }

    fn parse(json: &str) -> (Result<Bandplan, Fatal>, Diagnostics) {
        let mut diags = Diagnostics::new();
        let result = Bandplan::parse("test.json", json.as_bytes(), &mut diags);
        (result, diags)
    }

    #[test]
    fn embedded_default_parses_cleanly() {
        let mut diags = Diagnostics::new();
        let plan = Bandplan::parse("us.json", DEFAULT_US_JSON.as_bytes(), &mut diags)
            .expect("embedded bandplan must be valid");
        assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");
        assert_eq!(plan, Bandplan::default_us());
        assert!(plan.bands.len() > 20);
        assert_eq!(plan.name, "United States");
    }

    #[test]
    fn default_plan_structure() {
        let plan = Bandplan::default_us();
        assert!(plan.source.is_some());
        let mut last_low = Frequency::from_hz(0);
        let mut names = std::collections::HashSet::new();
        for band in &plan.bands {
            assert!(names.insert(&band.name), "duplicate band {}", band.name);
            assert!(band.source.is_some(), "{} has no source", band.name);
            // Bands are listed from low to high frequency, ranges within a band too.
            let first = band.ranges.first().expect("band has ranges");
            assert!(first.low > last_low, "{} is out of order", band.name);
            last_low = first.low;
            for pair in band.ranges.windows(2) {
                assert!(pair[0].high < pair[1].low, "{} ranges unsorted", band.name);
            }
            for range in &band.ranges {
                assert!(range.low <= range.high);
            }
            // Offsets must be plausible: positive and smaller than 5% of the band's lowest edge
            // would be too strict for 10 m, so just require less than the band's start frequency.
            for offset in &band.repeater_offsets {
                assert!(offset.hz() > 0 && *offset < first.low, "{}", band.name);
            }
            // Only amateur bands have an amateur service.
            if band.name.starts_with("Amateur") {
                assert_eq!(band.service, Service::Amateur, "{}", band.name);
            } else {
                assert_ne!(band.service, Service::Amateur, "{}", band.name);
            }
        }
    }

    #[test]
    fn default_plan_amateur_band_edges() {
        let plan = Bandplan::default_us();
        // (band, low edge, high edge) from 47 CFR 97.301, inclusive.
        let edges = [
            ("Amateur 2200m", "0.1357", "0.1378"),
            ("Amateur 630m", "0.472", "0.479"),
            ("Amateur 160m", "1.8", "2.0"),
            ("Amateur 80m/75m", "3.5", "4.0"),
            ("Amateur 60m", "5.3515", "5.3665"),
            ("Amateur 40m", "7.0", "7.3"),
            ("Amateur 30m", "10.1", "10.15"),
            ("Amateur 20m", "14.0", "14.35"),
            ("Amateur 17m", "18.068", "18.168"),
            ("Amateur 15m", "21.0", "21.45"),
            ("Amateur 12m", "24.89", "24.99"),
            ("Amateur 10m", "28.0", "29.7"),
            ("Amateur 6m", "50.0", "54.0"),
            ("Amateur 2m", "144.0", "148.0"),
            ("Amateur 70cm", "420.0", "450.0"),
            ("Amateur 33cm", "902.0", "928.0"),
            ("Amateur 23cm", "1240.0", "1300.0"),
        ];
        for (name, low, high) in edges {
            let band = plan.bands.iter().find(|b| b.name == name).expect(name);
            let first = band.ranges.first().unwrap();
            assert_eq!((first.low, first.high), (mhz(low), mhz(high)), "{name}");
            assert_eq!(band_name(&plan, low).as_deref(), Some(name));
            assert_eq!(band_name(&plan, high).as_deref(), Some(name));
        }
    }

    #[test]
    fn default_plan_known_frequencies() {
        let plan = Bandplan::default_us();
        assert_eq!(band_name(&plan, "146.520").as_deref(), Some("Amateur 2m"));
        assert_eq!(band_name(&plan, "148.000").as_deref(), Some("Amateur 2m"));
        assert_eq!(band_name(&plan, "148.001"), None);
        assert_eq!(band_name(&plan, "143.999"), None);
        assert_eq!(
            band_name(&plan, "223.500").as_deref(),
            Some("Amateur 1.25m")
        );
        assert_eq!(
            band_name(&plan, "219.500").as_deref(),
            Some("Amateur 1.25m")
        );
        // 220-222 MHz is not an amateur allocation.
        assert_eq!(band_name(&plan, "221.000"), None);
        assert_eq!(band_name(&plan, "446.000").as_deref(), Some("Amateur 70cm"));
        assert_eq!(band_name(&plan, "462.5625").as_deref(), Some("FRS/GMRS"));
        assert_eq!(band_name(&plan, "467.7125").as_deref(), Some("FRS/GMRS"));
        assert_eq!(band_name(&plan, "462.7500"), None);
        assert_eq!(band_name(&plan, "162.475").as_deref(), Some("NOAA Weather"));
        assert_eq!(band_name(&plan, "121.500").as_deref(), Some("Aviation"));
        assert_eq!(band_name(&plan, "156.800").as_deref(), Some("Marine VHF"));
        assert_eq!(
            band_name(&plan, "1296.100").as_deref(),
            Some("Amateur 23cm")
        );
    }

    #[test]
    fn default_plan_murs_channels_are_single_frequencies() {
        let plan = Bandplan::default_us();
        for channel in ["151.820", "151.880", "151.940", "154.570", "154.600"] {
            let band = plan.band_for(mhz(channel)).expect(channel);
            assert_eq!(band.name, "MURS");
            assert_eq!(band.service, Service::Murs);
        }
        // Between channels is not MURS.
        assert_eq!(band_name(&plan, "151.850"), None);
        assert_eq!(band_name(&plan, "154.585"), None);
        assert_eq!(band_name(&plan, "151.8201"), None);
    }

    #[test]
    fn default_plan_repeater_offsets() {
        let plan = Bandplan::default_us();
        let offsets = |freq: &str| -> Vec<Frequency> {
            plan.band_for(mhz(freq)).unwrap().repeater_offsets.clone()
        };
        assert_eq!(offsets("29.6"), vec![mhz("0.1")]);
        assert_eq!(offsets("52.0"), vec![mhz("0.5"), mhz("1.0")]);
        assert_eq!(offsets("146.94"), vec![mhz("0.6")]);
        assert_eq!(offsets("223.5"), vec![mhz("1.6")]);
        assert_eq!(offsets("446.0"), vec![mhz("5.0")]);
        assert_eq!(offsets("462.55"), vec![mhz("5.0")]);
        assert_eq!(offsets("927.0"), vec![mhz("12.0"), mhz("25.0")]);
        assert_eq!(offsets("1290.0"), vec![mhz("12.0"), mhz("20.0")]);
        assert!(offsets("151.82").is_empty());
    }

    #[test]
    fn json_round_trip() {
        let plan = Bandplan::default_us();
        let json = plan.to_json();
        assert!(json.contains("\"low_mhz\": \"144.000\""), "{json}");
        assert!(json.contains("\"0.1357\""), "{json}");
        let mut diags = Diagnostics::new();
        let back = Bandplan::parse("out.json", json.as_bytes(), &mut diags).unwrap();
        assert!(diags.is_empty());
        assert_eq!(back, plan);
    }

    #[test]
    fn parses_minimal_plan_and_finds_bands() {
        let json = plan_json(&band_json("Two", "144.0", "148.0"));
        let (result, diags) = parse(&json);
        let plan = result.unwrap();
        assert!(diags.is_empty());
        assert_eq!(plan.bands.len(), 1);
        assert!(plan.band_for(mhz("146.52")).is_some());
        assert!(plan.band_for(mhz("149.0")).is_none());
    }

    #[test]
    fn accepts_utf8_bom() {
        let mut bytes = b"\xEF\xBB\xBF".to_vec();
        bytes.extend_from_slice(plan_json(&band_json("Two", "144", "148")).as_bytes());
        let mut diags = Diagnostics::new();
        assert!(Bandplan::parse("t.json", &bytes, &mut diags).is_ok());
    }

    #[test]
    fn broken_json_is_fatal_with_line() {
        let (result, _) = parse("{\n  \"plungle_bandplan\": 1,\n  \"name\": \n}");
        let Err(Fatal(d)) = result else {
            panic!("expected error")
        };
        assert_eq!(d.code, Code::BandplanInvalid);
        assert_eq!(d.location.file.as_deref(), Some("test.json"));
        assert!(d.location.line.is_some());
    }

    #[test]
    fn missing_version_and_empty_input_are_fatal() {
        for text in ["", "[]", r#"{"name": "x", "bands": []}"#] {
            let (result, _) = parse(text);
            let Err(Fatal(d)) = result else {
                panic!("expected error for {text:?}")
            };
            assert_eq!(d.code, Code::BandplanInvalid, "{text:?}");
        }
        let (result, _) = parse(r#"{"plungle_bandplan": 0, "name": "x", "bands": []}"#);
        assert!(result.is_err());
    }

    #[test]
    fn newer_version_is_too_new_even_with_unknown_fields() {
        let (result, _) =
            parse(r#"{"plungle_bandplan": 99, "name": "x", "bands": [], "future_field": true}"#);
        let Err(Fatal(d)) = result else {
            panic!("expected error")
        };
        assert_eq!(d.code, Code::BandplanTooNew);
        assert!(d.message.contains("99"));
    }

    #[test]
    fn bad_frequency_text_is_fatal() {
        for bad in ["abc", "", "-1", "1e3", "144.0000001"] {
            let json = plan_json(&band_json("Two", bad, "148.0"));
            let (result, _) = parse(&json);
            let Err(Fatal(d)) = result else {
                panic!("expected error for {bad:?}")
            };
            assert_eq!(d.code, Code::BandplanInvalid, "{bad:?}");
            assert!(d.message.contains("frequency"), "{}", d.message);
        }
    }

    #[test]
    fn unknown_fields_and_services_are_rejected() {
        let typo = r#"{"plungle_bandplan": 1, "name": "x", "bands": [
            {"name": "a", "service": "amateur", "ranges": [{"low_mhz": "1", "high_mhz": "2"}], "repeater_offset_mhz": ["0.6"]}]}"#;
        assert!(parse(typo).0.is_err());
        let service = r#"{"plungle_bandplan": 1, "name": "x", "bands": [
            {"name": "a", "service": "ham", "ranges": [{"low_mhz": "1", "high_mhz": "2"}]}]}"#;
        assert!(parse(service).0.is_err());
    }

    #[test]
    fn backwards_range_is_an_error() {
        let json = plan_json(&band_json("Two", "148.0", "144.0"));
        let (result, diags) = parse(&json);
        assert!(result.is_err());
        let found: Vec<_> = diags.iter().collect();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].code, Code::BandRangeInvalid);
        assert_eq!(found[0].severity, Severity::Error);
        assert_eq!(found[0].location.item.as_ref().unwrap().name, "Two");
        assert!(found[0].message.contains("148 MHz to 144 MHz"));
    }

    #[test]
    fn single_frequency_range_is_allowed() {
        let json = plan_json(&band_json("One", "151.82", "151.82"));
        let (result, diags) = parse(&json);
        assert!(result.is_ok());
        assert!(diags.is_empty());
    }

    #[test]
    fn empty_ranges_empty_name_zero_offset_are_errors() {
        let json = plan_json(
            r#"{"name": "A", "service": "other", "ranges": []},
               {"name": " ", "service": "other", "ranges": [{"low_mhz": "1", "high_mhz": "2"}]},
               {"name": "C", "service": "amateur", "ranges": [{"low_mhz": "10", "high_mhz": "11"}], "repeater_offsets_mhz": ["0"]},
               {"name": "D", "service": "amateur", "ranges": [{"low_mhz": "0", "high_mhz": "1"}]}"#,
        );
        let (result, diags) = parse(&json);
        assert!(result.is_err());
        let codes: Vec<Code> = diags.iter().map(|d| d.code).collect();
        assert_eq!(
            codes,
            vec![
                Code::BandRangeInvalid,
                Code::BandplanInvalid,
                Code::BandplanInvalid,
                Code::BandRangeInvalid
            ]
        );
    }

    #[test]
    fn overlapping_bands_warn_but_are_usable() {
        let json = plan_json(&format!(
            "{}, {}, {}",
            band_json("A", "144.0", "148.0"),
            band_json("B", "146.0", "150.0"),
            band_json("C", "200.0", "201.0"),
        ));
        let (result, diags) = parse(&json);
        let plan = result.unwrap();
        let found: Vec<_> = diags.iter().collect();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].code, Code::BandOverlap);
        assert_eq!(found[0].severity, Severity::Warning);
        assert!(found[0].message.contains("146 MHz to 148 MHz"));
        // The first band listed wins in the overlap.
        assert_eq!(plan.band_for(mhz("147.0")).unwrap().name, "A");
        assert_eq!(plan.band_for(mhz("149.0")).unwrap().name, "B");
    }

    #[test]
    fn bands_touching_at_an_edge_overlap() {
        let json = plan_json(&format!(
            "{}, {}",
            band_json("A", "144.0", "148.0"),
            band_json("B", "148.0", "150.0"),
        ));
        let (result, diags) = parse(&json);
        assert!(result.is_ok());
        assert_eq!(diags.len(), 1);
        assert!(diags.iter().next().unwrap().message.contains("at 148 MHz"));
    }

    #[test]
    fn only_overlap_between_different_bands_is_reported_once_per_pair() {
        // Two ranges of A both overlap B: still one warning.
        let json = plan_json(
            r#"{"name": "A", "service": "other", "ranges": [{"low_mhz": "1", "high_mhz": "3"}, {"low_mhz": "5", "high_mhz": "7"}]},
               {"name": "B", "service": "other", "ranges": [{"low_mhz": "2", "high_mhz": "6"}]}"#,
        );
        let (result, diags) = parse(&json);
        assert!(result.is_ok());
        assert_eq!(diags.len(), 1);
    }

    #[test]
    fn frequencies_print_with_enough_decimals() {
        assert_eq!(format_mhz(Frequency::from_hz(144_000_000)), "144.000");
        assert_eq!(format_mhz(Frequency::from_hz(462_562_500)), "462.5625");
        assert_eq!(format_mhz(Frequency::from_hz(135_700)), "0.1357");
        assert_eq!(format_mhz(Frequency::from_hz(1)), "0.000001");
    }
}
