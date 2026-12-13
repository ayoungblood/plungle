//! Validated value types used by the codeplug model.
//!
//! Each type can only hold valid values, so once a CPS value has been parsed into one of these,
//! the rest of plungle doesn't need to check it again. Parsing functions return a
//! [`ValueError`] describing what was wrong, which drivers turn into diagnostics.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Why a value could not be parsed or constructed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ValueError(pub String);

fn err(msg: impl Into<String>) -> ValueError {
    ValueError(msg.into())
}

/// Parses a non-negative decimal number with at most `max_decimals` fractional digits into an
/// integer scaled by `10^max_decimals`, exactly (no floating point). Accepts "146.52", "146",
/// ".5", surrounding whitespace. Rejects signs, exponents, and extra digits.
pub(crate) fn parse_fixed(text: &str, max_decimals: u32) -> Result<u64, ValueError> {
    let text = text.trim();
    let (int_part, frac_part) = match text.split_once('.') {
        Some((i, f)) => (i, f),
        None => (text, ""),
    };
    if int_part.is_empty() && frac_part.is_empty() {
        return Err(err(format!("\"{text}\" is not a number")));
    }
    let all_digits = |s: &str| s.chars().all(|c| c.is_ascii_digit());
    if !all_digits(int_part) || !all_digits(frac_part) {
        return Err(err(format!("\"{text}\" is not a number")));
    }
    // Trailing zeros beyond the precision are harmless ("146.5200000").
    let frac_trimmed = frac_part.trim_end_matches('0');
    if frac_trimmed.len() > max_decimals as usize {
        return Err(err(format!(
            "\"{text}\" has more than {max_decimals} decimal places"
        )));
    }
    let scale = 10u64.pow(max_decimals);
    let int_value: u64 = if int_part.is_empty() {
        0
    } else {
        int_part
            .parse()
            .map_err(|_| err(format!("\"{text}\" is too large")))?
    };
    let mut frac_value: u64 = 0;
    for (i, c) in frac_trimmed.chars().enumerate() {
        let digit = u64::from(c.to_digit(10).unwrap_or(0));
        frac_value += digit * 10u64.pow(max_decimals - 1 - i as u32);
    }
    int_value
        .checked_mul(scale)
        .and_then(|v| v.checked_add(frac_value))
        .ok_or_else(|| err(format!("\"{text}\" is too large")))
}

/// Formats `value / 10^decimals` with at least `min_decimals` and at most `decimals` fractional
/// digits (trailing zeros beyond `min_decimals` removed).
pub(crate) fn format_fixed(value: u64, decimals: u32, min_decimals: u32) -> String {
    let scale = 10u64.pow(decimals);
    let int_part = value / scale;
    let mut frac = format!("{:0width$}", value % scale, width = decimals as usize);
    while frac.len() > min_decimals as usize && frac.ends_with('0') {
        frac.pop();
    }
    if frac.is_empty() {
        int_part.to_string()
    } else {
        format!("{int_part}.{frac}")
    }
}

/// A radio frequency, stored exactly as an integer number of hertz.
///
/// Serialized in plungle JSON as an integer (Hz).
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Frequency(u64);

impl Frequency {
    pub const fn from_hz(hz: u64) -> Self {
        Frequency(hz)
    }

    pub const fn from_khz(khz: u64) -> Self {
        Frequency(khz * 1_000)
    }

    pub const fn from_mhz(mhz: u64) -> Self {
        Frequency(mhz * 1_000_000)
    }

    pub const fn hz(self) -> u64 {
        self.0
    }

    /// Parses a frequency written in MHz ("146.52", "146.520000"), exactly, to 1 Hz.
    pub fn parse_mhz(text: &str) -> Result<Self, ValueError> {
        parse_fixed(text, 6)
            .map(Frequency)
            .map_err(|e| err(format!("frequency {e}")))
    }

    /// Parses a frequency written in kHz ("12.5", "25"), exactly, to 1 Hz.
    pub fn parse_khz(text: &str) -> Result<Self, ValueError> {
        parse_fixed(text, 3)
            .map(Frequency)
            .map_err(|e| err(format!("frequency {e}")))
    }

    /// MHz with exactly `decimals` fractional digits (0-6), e.g. `format_mhz(5)` → "146.52000".
    /// Digits beyond `decimals` are truncated; check [`Frequency::fits_mhz_decimals`] first.
    pub fn format_mhz(self, decimals: u32) -> String {
        let decimals = decimals.min(6);
        let value = self.0 / 10u64.pow(6 - decimals);
        format_fixed(value, decimals, decimals)
    }

    /// Whether the frequency can be written in MHz with `decimals` digits without losing precision.
    pub fn fits_mhz_decimals(self, decimals: u32) -> bool {
        decimals >= 6 || self.0.is_multiple_of(10u64.pow(6 - decimals))
    }

    /// Absolute difference between two frequencies.
    pub fn abs_diff(self, other: Frequency) -> Frequency {
        Frequency(self.0.abs_diff(other.0))
    }
}

impl fmt::Display for Frequency {
    /// Human-readable, e.g. "146.52 MHz", "12.5 kHz", "88 Hz".
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0 >= 1_000_000 {
            write!(f, "{} MHz", format_fixed(self.0, 6, 0))
        } else if self.0 >= 1_000 {
            write!(f, "{} kHz", format_fixed(self.0, 3, 0))
        } else {
            write!(f, "{} Hz", self.0)
        }
    }
}

/// A CTCSS (sub-audible) tone, stored in tenths of a hertz (88.5 Hz → 885).
///
/// Serialized in plungle JSON as a number in Hz (`88.5`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CtcssTone(u16);

impl CtcssTone {
    /// The 50 standard EIA/TIA tones, in tenths of a hertz.
    pub const STANDARD: [u16; 50] = [
        670, 693, 719, 744, 770, 797, 825, 854, 885, 915, 948, 974, 1000, 1035, 1072, 1109, 1148,
        1188, 1230, 1273, 1318, 1365, 1413, 1462, 1514, 1567, 1598, 1622, 1655, 1679, 1713, 1738,
        1773, 1799, 1835, 1862, 1899, 1928, 1966, 1995, 2035, 2065, 2107, 2181, 2257, 2291, 2336,
        2418, 2503, 2541,
    ];

    /// Accepts any tone from 50.0 to 300.0 Hz (radios support non-standard tones).
    pub fn from_decihertz(dhz: u16) -> Result<Self, ValueError> {
        if (500..=3000).contains(&dhz) {
            Ok(CtcssTone(dhz))
        } else {
            Err(err(format!(
                "CTCSS tone {} Hz is outside 50-300 Hz",
                format_fixed(u64::from(dhz), 1, 1)
            )))
        }
    }

    /// Parses "88.5", "88.50", "100".
    pub fn parse_hz(text: &str) -> Result<Self, ValueError> {
        let value = parse_fixed(text, 1).map_err(|e| err(format!("CTCSS tone {e}")))?;
        let dhz =
            u16::try_from(value).map_err(|_| err(format!("CTCSS tone \"{text}\" is too large")))?;
        CtcssTone::from_decihertz(dhz)
    }

    pub fn decihertz(self) -> u16 {
        self.0
    }

    pub fn is_standard(self) -> bool {
        CtcssTone::STANDARD.contains(&self.0)
    }

    /// "88.5", always one decimal.
    pub fn format_hz(self) -> String {
        format_fixed(u64::from(self.0), 1, 1)
    }
}

impl fmt::Display for CtcssTone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} Hz", self.format_hz())
    }
}

impl Serialize for CtcssTone {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_f64(f64::from(self.0) / 10.0)
    }
}

impl<'de> Deserialize<'de> for CtcssTone {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let hz = f64::deserialize(d)?;
        let dhz = (hz * 10.0).round();
        if !(0.0..=f64::from(u16::MAX)).contains(&dhz) || ((hz * 10.0) - dhz).abs() > 1e-6 {
            return Err(serde::de::Error::custom(format!(
                "CTCSS tone {hz} must be in Hz with at most one decimal"
            )));
        }
        CtcssTone::from_decihertz(dhz as u16).map_err(serde::de::Error::custom)
    }
}

/// DCS code polarity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DcsPolarity {
    Normal,
    Inverted,
}

/// A DCS (digital-coded squelch) code: three octal digits plus polarity, e.g. D023N.
///
/// Serialized in plungle JSON as a string like `"D023N"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DcsCode {
    /// The code's value (octal 023 → decimal 19).
    code: u16,
    polarity: DcsPolarity,
}

impl DcsCode {
    /// `octal_digits` is the code as written, e.g. "023".
    pub fn new(octal_digits: &str, polarity: DcsPolarity) -> Result<Self, ValueError> {
        let digits = octal_digits.trim();
        if digits.is_empty()
            || digits.len() > 3
            || !digits.chars().all(|c| ('0'..='7').contains(&c))
        {
            return Err(err(format!(
                "DCS code \"{digits}\" must be 1-3 octal digits"
            )));
        }
        let code = u16::from_str_radix(digits, 8)
            .map_err(|_| err(format!("DCS code \"{digits}\" is not octal")))?;
        Ok(DcsCode { code, polarity })
    }

    /// Parses the common spellings: "D023N", "D023I", "023N", "D023" (normal), case-insensitive.
    pub fn parse(text: &str) -> Result<Self, ValueError> {
        let t = text.trim().to_ascii_uppercase();
        let t = t.strip_prefix('D').unwrap_or(&t);
        let (digits, polarity) = if let Some(d) = t.strip_suffix('N') {
            (d, DcsPolarity::Normal)
        } else if let Some(d) = t.strip_suffix('I') {
            (d, DcsPolarity::Inverted)
        } else {
            (t, DcsPolarity::Normal)
        };
        DcsCode::new(digits, polarity)
            .map_err(|_| err(format!("\"{}\" is not a DCS code", text.trim())))
    }

    /// The three octal digits, e.g. "023".
    pub fn octal(self) -> String {
        format!("{:03o}", self.code)
    }

    pub fn polarity(self) -> DcsPolarity {
        self.polarity
    }

    /// "D023N" / "D023I".
    pub fn format(self) -> String {
        let p = match self.polarity {
            DcsPolarity::Normal => 'N',
            DcsPolarity::Inverted => 'I',
        };
        format!("D{}{}", self.octal(), p)
    }
}

impl fmt::Display for DcsCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.format())
    }
}

impl Serialize for DcsCode {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.format())
    }
}

impl<'de> Deserialize<'de> for DcsCode {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        DcsCode::parse(&text).map_err(serde::de::Error::custom)
    }
}

/// A squelch tone or code (sent or required on receive).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    Ctcss(CtcssTone),
    Dcs(DcsCode),
}

impl fmt::Display for Tone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Tone::Ctcss(t) => t.fmt(f),
            Tone::Dcs(c) => c.fmt(f),
        }
    }
}

/// Transmit power.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Power {
    /// Whatever the radio's default (or global setting) is.
    #[default]
    Default,
    /// An explicit nominal output power.
    Milliwatts(u32),
}

impl Power {
    pub const fn watts(w: u32) -> Self {
        Power::Milliwatts(w * 1000)
    }
}

impl fmt::Display for Power {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Power::Default => f.write_str("default"),
            Power::Milliwatts(mw) => write!(f, "{} W", format_fixed(u64::from(*mw), 3, 0)),
        }
    }
}

/// Transmit timeout timer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Timeout {
    #[default]
    Default,
    /// No timeout.
    Off,
    Seconds(u32),
}

impl fmt::Display for Timeout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Timeout::Default => f.write_str("default"),
            Timeout::Off => f.write_str("off"),
            Timeout::Seconds(s) => write!(f, "{s} s"),
        }
    }
}

/// Receive squelch level.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Squelch {
    #[default]
    Default,
    /// 0 (open) to 100 (tightest).
    Percent(u8),
}

/// A DMR color code, 0-15.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(try_from = "u8", into = "u8")]
pub struct ColorCode(u8);

impl ColorCode {
    pub fn new(value: u8) -> Result<Self, ValueError> {
        if value <= 15 {
            Ok(ColorCode(value))
        } else {
            Err(err(format!("color code {value} is outside 0-15")))
        }
    }

    pub fn value(self) -> u8 {
        self.0
    }
}

impl TryFrom<u8> for ColorCode {
    type Error = ValueError;
    fn try_from(v: u8) -> Result<Self, Self::Error> {
        ColorCode::new(v)
    }
}

impl From<ColorCode> for u8 {
    fn from(c: ColorCode) -> u8 {
        c.0
    }
}

/// A DMR timeslot.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub enum Timeslot {
    #[default]
    One,
    Two,
}

impl TryFrom<u8> for Timeslot {
    type Error = ValueError;
    fn try_from(v: u8) -> Result<Self, Self::Error> {
        match v {
            1 => Ok(Timeslot::One),
            2 => Ok(Timeslot::Two),
            _ => Err(err(format!("timeslot {v} must be 1 or 2"))),
        }
    }
}

impl From<Timeslot> for u8 {
    fn from(t: Timeslot) -> u8 {
        match t {
            Timeslot::One => 1,
            Timeslot::Two => 2,
        }
    }
}

/// A DMR ID or talkgroup number (24 bits: 1-16776415 are valid user/group numbers; 16777215 is
/// "all call").
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "u32", into = "u32")]
pub struct DmrNumber(u32);

impl DmrNumber {
    pub const ALL_CALL: DmrNumber = DmrNumber(16_777_215);

    pub fn new(value: u32) -> Result<Self, ValueError> {
        if (1..=16_777_215).contains(&value) {
            Ok(DmrNumber(value))
        } else {
            Err(err(format!("DMR number {value} is outside 1-16777215")))
        }
    }

    pub fn parse(text: &str) -> Result<Self, ValueError> {
        let t = text.trim();
        let value: u32 = t
            .parse()
            .map_err(|_| err(format!("\"{t}\" is not a DMR ID")))?;
        DmrNumber::new(value)
    }

    pub fn value(self) -> u32 {
        self.0
    }
}

impl TryFrom<u32> for DmrNumber {
    type Error = ValueError;
    fn try_from(v: u32) -> Result<Self, Self::Error> {
        DmrNumber::new(v)
    }
}

impl From<DmrNumber> for u32 {
    fn from(n: DmrNumber) -> u32 {
        n.0
    }
}

impl fmt::Display for DmrNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frequency_parses_exactly() {
        assert_eq!(Frequency::parse_mhz("146.52").unwrap().hz(), 146_520_000);
        assert_eq!(
            Frequency::parse_mhz(" 446.00625 ").unwrap().hz(),
            446_006_250
        );
        assert_eq!(
            Frequency::parse_mhz("146.5200000").unwrap().hz(),
            146_520_000
        );
        assert_eq!(Frequency::parse_mhz("146").unwrap().hz(), 146_000_000);
        assert_eq!(Frequency::parse_khz("12.5").unwrap().hz(), 12_500);
        for bad in [
            "",
            ".",
            "abc",
            "-1",
            "1e6",
            "146.5200001",
            "1.2.3",
            "99999999999999999",
        ] {
            assert!(Frequency::parse_mhz(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn frequency_formats() {
        let f = Frequency::from_hz(146_520_000);
        assert_eq!(f.format_mhz(5), "146.52000");
        assert_eq!(f.format_mhz(0), "146");
        assert_eq!(f.to_string(), "146.52 MHz");
        assert_eq!(Frequency::from_hz(12_500).to_string(), "12.5 kHz");
        assert!(Frequency::from_hz(446_006_250).fits_mhz_decimals(5));
        assert!(!Frequency::from_hz(446_006_250).fits_mhz_decimals(4));
    }

    #[test]
    fn ctcss() {
        let t = CtcssTone::parse_hz("88.5").unwrap();
        assert_eq!(t.decihertz(), 885);
        assert!(t.is_standard());
        // The EIA tone between 146.2 and 156.7 is 151.4, not 150.0.
        assert!(CtcssTone::parse_hz("151.4").unwrap().is_standard());
        assert!(!CtcssTone::parse_hz("150.0").unwrap().is_standard());
        assert_eq!(t.format_hz(), "88.5");
        assert_eq!(CtcssTone::parse_hz("100").unwrap().format_hz(), "100.0");
        assert!(CtcssTone::parse_hz("88.55").is_err());
        assert!(CtcssTone::parse_hz("20").is_err());
        let json = serde_json::to_string(&t).unwrap();
        assert_eq!(json, "88.5");
        assert_eq!(serde_json::from_str::<CtcssTone>(&json).unwrap(), t);
        assert!(serde_json::from_str::<CtcssTone>("88.55").is_err());
    }

    #[test]
    fn dcs() {
        let c = DcsCode::parse("D023N").unwrap();
        assert_eq!(c.octal(), "023");
        assert_eq!(c.format(), "D023N");
        assert_eq!(DcsCode::parse("754i").unwrap().format(), "D754I");
        assert_eq!(DcsCode::parse("D23").unwrap().format(), "D023N");
        assert!(DcsCode::parse("D089N").is_err());
        assert!(DcsCode::parse("D1234N").is_err());
        assert_eq!(serde_json::to_string(&c).unwrap(), "\"D023N\"");
    }

    #[test]
    fn small_types_reject_out_of_range() {
        assert!(ColorCode::new(16).is_err());
        assert!(Timeslot::try_from(3).is_err());
        assert!(DmrNumber::new(0).is_err());
        assert!(DmrNumber::new(16_777_216).is_err());
        assert!(serde_json::from_str::<ColorCode>("16").is_err());
        assert_eq!(Power::watts(5).to_string(), "5 W");
        assert_eq!(Power::Milliwatts(2500).to_string(), "2.5 W");
    }
}
