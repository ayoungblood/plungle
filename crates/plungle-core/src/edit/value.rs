//! [`FieldValue`]: the typed value of one field, with parsing of what the user typed, formatting
//! for the grid, and sort keys. One enum serves reading, writing, display, and sorting, so these
//! can't drift apart.

use std::cmp::Ordering;

use super::fields::{FieldInfo, FieldType};
use super::items::{ItemList, list};
use super::view::Context;
use crate::diagnostics::{Code, Diagnostic, Fatal};
use crate::model::{Codeplug, Id};
use crate::values::{
    CtcssTone, DcsCode, Frequency, Power, Squelch, Timeout, Tone, format_fixed, parse_fixed,
};

/// The value of one field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FieldValue {
    Text(String),
    Freq(Frequency),
    /// TX minus RX in hertz.
    Offset(i64),
    Tone(Option<Tone>),
    Power(Power),
    Timeout(Timeout),
    Squelch(Squelch),
    /// The option's `value` (see [`FieldInfo::options`]); bandwidth can hold other kHz values.
    Enum(String),
    Bool(bool),
    Number(u32),
    Ref(Option<Id>),
    /// A calculated count (members, used by).
    Count(usize),
    /// Calculated text (zones).
    Names(String),
}

/// Frequencies above this are certainly typos (and keep offset arithmetic far from overflow).
pub(crate) const MAX_FREQUENCY_HZ: u64 = 100_000_000_000;

/// The highest power accepted when typed: 100 W.
const MAX_POWER_MW: u64 = 100_000;

// --- formatting --------------------------------------------------------------------------------

/// MHz with at least `min_decimals` and at most 6 fractional digits ("146.94", "146.940").
pub(crate) fn mhz_text(hz: u64, min_decimals: usize) -> String {
    let mut text = Frequency::from_hz(hz).format_mhz(6);
    while text.ends_with('0')
        && text
            .split_once('.')
            .is_some_and(|(_, f)| f.len() > min_decimals)
    {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

pub(crate) fn offset_text(hz: i64) -> String {
    let sign = match hz.cmp(&0) {
        Ordering::Greater => "+",
        Ordering::Less => "-",
        Ordering::Equal => "",
    };
    format!("{sign}{}", mhz_text(hz.unsigned_abs(), 0))
}

impl FieldValue {
    /// `(cell, value)`: display text for the grid, and text that [`parse_value`] accepts back.
    pub fn format(&self, info: &FieldInfo, ctx: &Context) -> (String, String) {
        match self {
            FieldValue::Text(s) | FieldValue::Names(s) => (s.clone(), s.clone()),
            FieldValue::Freq(f) => (mhz_text(f.hz(), 3), mhz_text(f.hz(), 0)),
            FieldValue::Offset(hz) => (offset_text(*hz), offset_text(*hz)),
            FieldValue::Tone(None) => (String::new(), String::new()),
            FieldValue::Tone(Some(Tone::Ctcss(t))) => (t.format_hz(), t.format_hz()),
            FieldValue::Tone(Some(Tone::Dcs(c))) => (c.format(), c.format()),
            FieldValue::Power(p) => {
                let value = match p {
                    Power::Default => "default".to_string(),
                    Power::Milliwatts(mw) => format_fixed(u64::from(*mw), 3, 0),
                };
                (p.to_string(), value)
            }
            FieldValue::Timeout(t) => {
                let value = match t {
                    Timeout::Seconds(s) => s.to_string(),
                    other => other.to_string(),
                };
                (t.to_string(), value)
            }
            FieldValue::Squelch(Squelch::Default) => ("default".into(), "default".into()),
            FieldValue::Squelch(Squelch::Percent(p)) => (format!("{p}%"), p.to_string()),
            FieldValue::Enum(v) => {
                let label = info.options.iter().find(|o| o.value == v).map(|o| o.label);
                // Bandwidths other than the listed ones still show something sensible.
                let cell = match (label, info.key) {
                    (Some(label), _) => label.to_string(),
                    (None, "bandwidth") => format!("{v} kHz"),
                    (None, _) => v.clone(),
                };
                (cell, v.clone())
            }
            FieldValue::Bool(b) => (if *b { "Yes" } else { "No" }.into(), b.to_string()),
            FieldValue::Number(n) => (n.to_string(), n.to_string()),
            FieldValue::Count(n) => (n.to_string(), n.to_string()),
            FieldValue::Ref(None) => (String::new(), String::new()),
            FieldValue::Ref(Some(id)) => {
                // A reference to a missing item shows its id so the problem is visible.
                let name = info
                    .reference
                    .and_then(|kind| ctx.name(kind, id))
                    .unwrap_or_else(|| id.as_str());
                (name.to_string(), id.to_string())
            }
        }
    }

    /// The key to sort by, or `None` for blanks (which sort last in either direction).
    pub fn sort_key(&self, info: &FieldInfo, ctx: &Context) -> Option<SortKey> {
        let num = |n: i64| Some(SortKey::Num(n));
        match self {
            FieldValue::Text(s) => Some(SortKey::Text(s.to_lowercase())),
            FieldValue::Names(s) if s.is_empty() => None,
            FieldValue::Names(s) => Some(SortKey::Text(s.to_lowercase())),
            FieldValue::Freq(f) => num(i64::try_from(f.hz()).unwrap_or(i64::MAX)),
            FieldValue::Offset(hz) => num(*hz),
            FieldValue::Tone(None) => None,
            // CTCSS (tenths of Hz, at most 3000) sorts before DCS (code and polarity).
            FieldValue::Tone(Some(Tone::Ctcss(t))) => num(i64::from(t.decihertz())),
            FieldValue::Tone(Some(Tone::Dcs(c))) => {
                let inverted = i64::from(c.polarity() == crate::values::DcsPolarity::Inverted);
                let code = i64::from_str_radix(&c.octal(), 8).unwrap_or(0);
                num(10_000 + code * 2 + inverted)
            }
            // "default" sorts before explicit values; "off" (no timeout) after all of them.
            FieldValue::Power(Power::Default) => num(-1),
            FieldValue::Power(Power::Milliwatts(mw)) => num(i64::from(*mw)),
            FieldValue::Timeout(Timeout::Default) => num(-1),
            FieldValue::Timeout(Timeout::Seconds(s)) => num(i64::from(*s)),
            FieldValue::Timeout(Timeout::Off) => num(i64::MAX),
            FieldValue::Squelch(Squelch::Default) => num(-1),
            FieldValue::Squelch(Squelch::Percent(p)) => num(i64::from(*p)),
            // Enums sort in the order the options are listed.
            FieldValue::Enum(v) => match info.options.iter().position(|o| o.value == v) {
                Some(i) => num(i as i64),
                None => v
                    .parse::<f64>()
                    .ok()
                    .map(|f| SortKey::Num((f * 1000.0) as i64)),
            },
            FieldValue::Bool(b) => num(i64::from(*b)),
            FieldValue::Number(n) => num(i64::from(*n)),
            FieldValue::Count(n) => num(i64::try_from(*n).unwrap_or(i64::MAX)),
            FieldValue::Ref(None) => None,
            FieldValue::Ref(Some(id)) => {
                let name = info.reference.and_then(|kind| ctx.name(kind, id));
                Some(SortKey::Text(name.unwrap_or(id.as_str()).to_lowercase()))
            }
        }
    }
}

/// A comparable sort key; one column only ever produces one variant.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum SortKey {
    Num(i64),
    Text(String),
}

// --- parsing -----------------------------------------------------------------------------------

/// A rejected value: E0001 with what was expected and an example.
fn bad(info: &FieldInfo, message: String, help: &str) -> Fatal {
    Diagnostic::new(Code::InvalidEdit, message)
        .field(info.key)
        .help(help)
        .into()
}

/// `head` of `text` if `text` ends with `suffix`, ignoring ASCII case.
fn strip_suffix_ci<'a>(text: &'a str, suffix: &str) -> Option<&'a str> {
    let cut = text.len().checked_sub(suffix.len())?;
    let head = text.get(..cut)?;
    let tail = text.get(cut..)?;
    tail.eq_ignore_ascii_case(suffix).then_some(head)
}

/// Lowercase, '_' and '-' as spaces, single spaces ("Channel_free" → "channel free").
fn normalize(text: &str) -> String {
    text.to_lowercase()
        .replace(['_', '-'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Parses what the user typed into the value of `info`'s type. Lenient about whitespace, units,
/// and case; strict about meaning. References are checked against `codeplug`.
pub(crate) fn parse_value(
    info: &FieldInfo,
    text: &str,
    codeplug: &Codeplug,
) -> Result<FieldValue, Fatal> {
    let text = text.trim();
    match info.field_type {
        FieldType::Text => parse_text(info, text),
        FieldType::Frequency => parse_frequency(info, text).map(FieldValue::Freq),
        FieldType::Offset => parse_offset(info, text),
        FieldType::Tone => parse_tone(info, text),
        FieldType::Power => parse_power(info, text),
        FieldType::Timeout => parse_timeout(info, text),
        FieldType::Squelch => parse_squelch(info, text),
        FieldType::Enum => parse_enum(info, text),
        FieldType::Bool => parse_bool(info, text),
        FieldType::Number => parse_number(info, text),
        FieldType::Reference => parse_reference(info, text, codeplug),
        FieldType::Derived => Err(Diagnostic::new(
            Code::UnknownTarget,
            format!("\"{}\" is calculated and cannot be edited.", info.label),
        )
        .field(info.key)
        .into()),
    }
}

fn parse_text(info: &FieldInfo, text: &str) -> Result<FieldValue, Fatal> {
    if text.is_empty() {
        return Err(bad(
            info,
            format!("The {} cannot be empty.", info.label.to_lowercase()),
            "Type a name.",
        ));
    }
    if text.chars().any(char::is_control) {
        return Err(bad(
            info,
            format!(
                "The {} cannot contain line breaks or tabs.",
                info.label.to_lowercase()
            ),
            "Remove the special characters.",
        ));
    }
    Ok(FieldValue::Text(text.to_string()))
}

fn parse_frequency(info: &FieldInfo, text: &str) -> Result<Frequency, Fatal> {
    let number = strip_suffix_ci(text, "mhz").unwrap_or(text).trim();
    let help = "Type the frequency in MHz, for example 146.520.";
    let freq = Frequency::parse_mhz(number)
        .map_err(|_| bad(info, format!("\"{text}\" is not a frequency in MHz."), help))?;
    if freq.hz() == 0 || freq.hz() > MAX_FREQUENCY_HZ {
        return Err(bad(
            info,
            format!("\"{text}\" is not a usable frequency."),
            help,
        ));
    }
    Ok(freq)
}

fn parse_offset(info: &FieldInfo, text: &str) -> Result<FieldValue, Fatal> {
    let help = "Type the offset in MHz with a sign, for example +0.6, -5, or 0 for simplex.";
    let unsigned = strip_suffix_ci(text, "mhz").unwrap_or(text).trim();
    let (negative, digits) = match unsigned.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, unsigned.strip_prefix('+').unwrap_or(unsigned)),
    };
    let hz = Frequency::parse_mhz(digits.trim())
        .map_err(|_| bad(info, format!("\"{text}\" is not an offset in MHz."), help))?
        .hz();
    if hz > MAX_FREQUENCY_HZ {
        return Err(bad(
            info,
            format!("\"{text}\" is too large for an offset."),
            help,
        ));
    }
    let hz = i64::try_from(hz).unwrap_or(i64::MAX);
    Ok(FieldValue::Offset(if negative { -hz } else { hz }))
}

fn parse_tone(info: &FieldInfo, text: &str) -> Result<FieldValue, Fatal> {
    let help = "Leave blank for none, or type a CTCSS tone like 100.0 or a DCS code like D023N.";
    let lower = text.to_lowercase();
    if lower.is_empty() || lower == "none" || lower == "off" {
        return Ok(FieldValue::Tone(None));
    }
    let hz_text = strip_suffix_ci(text, "hz").unwrap_or(text).trim();
    let looks_dcs = lower.starts_with('d') || lower.ends_with('n') || lower.ends_with('i');
    let tone = if looks_dcs {
        DcsCode::parse(text).map(Tone::Dcs)
    } else {
        CtcssTone::parse_hz(hz_text).map(Tone::Ctcss)
    };
    tone.map(|t| FieldValue::Tone(Some(t))).map_err(|_| {
        bad(
            info,
            format!("\"{text}\" is not a CTCSS tone or DCS code."),
            help,
        )
    })
}

fn parse_power(info: &FieldInfo, text: &str) -> Result<FieldValue, Fatal> {
    let help = "Type \"default\" or the power in watts, for example 5, 0.5, or 500 mW.";
    // A bare number is watts; anything above this is almost certainly meant as milliwatts.
    let too_high_help = "Enter watts (5, 0.5) or milliwatts (500 mW).";
    let lower = text.to_lowercase();
    if lower.is_empty() || lower == "default" {
        return Ok(FieldValue::Power(Power::Default));
    }
    let not_power = || bad(info, format!("\"{text}\" is not a power level."), help);
    // Milliwatts are whole numbers; watts may have up to three decimals (exact to the mW).
    let milliwatts = match strip_suffix_ci(&lower, "mw") {
        Some(mw) => mw.trim().parse::<u64>().map_err(|_| not_power())?,
        None => {
            let watts = strip_suffix_ci(&lower, "w").unwrap_or(&lower).trim();
            parse_fixed(watts, 3).map_err(|_| not_power())?
        }
    };
    if milliwatts > MAX_POWER_MW {
        return Err(bad(
            info,
            format!("\"{text}\" is more than {} W.", MAX_POWER_MW / 1000),
            too_high_help,
        ));
    }
    match u32::try_from(milliwatts) {
        Ok(mw) if mw > 0 => Ok(FieldValue::Power(Power::Milliwatts(mw))),
        _ => Err(bad(
            info,
            format!("\"{text}\" is not a usable power level."),
            help,
        )),
    }
}

fn parse_timeout(info: &FieldInfo, text: &str) -> Result<FieldValue, Fatal> {
    let help = "Type \"default\", \"off\", or the time in seconds, for example 180.";
    let lower = text.to_lowercase();
    if lower.is_empty() || lower == "default" {
        return Ok(FieldValue::Timeout(Timeout::Default));
    }
    if lower == "off" || lower == "none" {
        return Ok(FieldValue::Timeout(Timeout::Off));
    }
    let number = ["seconds", "sec", "s"]
        .iter()
        .find_map(|unit| strip_suffix_ci(&lower, unit))
        .unwrap_or(&lower)
        .trim();
    match number.parse::<u32>() {
        Ok(0) => Err(bad(
            info,
            "A timeout of 0 seconds is not allowed.".into(),
            "Type \"off\" to turn the timeout off, or a number of seconds.",
        )),
        Ok(s) => Ok(FieldValue::Timeout(Timeout::Seconds(s))),
        Err(_) => Err(bad(info, format!("\"{text}\" is not a timeout."), help)),
    }
}

fn parse_squelch(info: &FieldInfo, text: &str) -> Result<FieldValue, Fatal> {
    let lower = text.to_lowercase();
    if lower.is_empty() || lower == "default" {
        return Ok(FieldValue::Squelch(Squelch::Default));
    }
    let number = lower.strip_suffix('%').unwrap_or(&lower).trim();
    match number.parse::<u8>() {
        Ok(p) if p <= 100 => Ok(FieldValue::Squelch(Squelch::Percent(p))),
        _ => Err(bad(
            info,
            format!("\"{text}\" is not a squelch level."),
            "Type \"default\" or a number from 0 to 100.",
        )),
    }
}

fn parse_bool(info: &FieldInfo, text: &str) -> Result<FieldValue, Fatal> {
    match normalize(text).as_str() {
        "true" | "yes" | "y" | "on" | "1" | "x" => Ok(FieldValue::Bool(true)),
        "false" | "no" | "n" | "off" | "0" | "" => Ok(FieldValue::Bool(false)),
        _ => Err(bad(
            info,
            format!("\"{text}\" is not yes or no."),
            "Type yes or no.",
        )),
    }
}

fn parse_number(info: &FieldInfo, text: &str) -> Result<FieldValue, Fatal> {
    let (min, max) = (info.min.unwrap_or(0), info.max.unwrap_or(u32::MAX));
    let help = format!("Type a whole number from {min} to {max}.");
    match text.parse::<u32>() {
        Ok(n) if (min..=max).contains(&n) => Ok(FieldValue::Number(n)),
        Ok(_) => Err(bad(info, format!("{text} is outside {min}-{max}."), &help)),
        Err(_) => Err(bad(
            info,
            format!("\"{text}\" is not a whole number."),
            &help,
        )),
    }
}

fn parse_enum(info: &FieldInfo, text: &str) -> Result<FieldValue, Fatal> {
    let mut wanted = normalize(text);
    // Accept "ts2", "slot 2", "12.5 kHz", "25k" for the options "2", "12.5", "25".
    if info.key == "timeslot" {
        wanted = wanted
            .trim_start_matches("ts")
            .trim_start_matches("slot")
            .trim()
            .to_string();
    }
    let bandwidth = if info.key == "bandwidth" {
        let number = wanted.trim_end_matches("khz").trim_end_matches('k').trim();
        Frequency::parse_khz(number).ok()
    } else {
        None
    };
    let found = info.options.iter().find(|o| {
        normalize(o.value) == wanted
            || normalize(o.label) == wanted
            || bandwidth.is_some_and(|bw| Frequency::parse_khz(o.value).ok() == Some(bw))
    });
    match found {
        Some(o) => Ok(FieldValue::Enum(o.value.to_string())),
        None => {
            let choices: Vec<&str> = info.options.iter().map(|o| o.label).collect();
            Err(bad(
                info,
                format!("\"{text}\" is not a valid {}.", info.label.to_lowercase()),
                &format!("Choose one of: {}.", choices.join(", ")),
            ))
        }
    }
}

/// A reference is given as the item's id; a name is accepted when exactly one item has it.
fn parse_reference(info: &FieldInfo, text: &str, codeplug: &Codeplug) -> Result<FieldValue, Fatal> {
    let Some(kind) = info.reference else {
        return Err(bad(
            info,
            "This field has no list to choose from.".into(),
            "",
        ));
    };
    if text.is_empty() {
        return Ok(FieldValue::Ref(None));
    }
    let Some(items) = list(codeplug, kind) else {
        return Err(bad(
            info,
            "This field has no list to choose from.".into(),
            "",
        ));
    };
    let ids = items.ids();
    if let Some(id) = ids.iter().find(|id| id.as_str() == text) {
        return Ok(FieldValue::Ref(Some((*id).clone())));
    }
    let by_name = matching_names(items, text);
    match by_name.as_slice() {
        [index] => Ok(FieldValue::Ref(ids.get(*index).map(|id| (*id).clone()))),
        [] if normalize(text) == "none" => Ok(FieldValue::Ref(None)),
        [] => Err(Diagnostic::new(
            Code::UnknownTarget,
            format!("There is no {} \"{text}\".", kind.noun()),
        )
        .field(info.key)
        .help(format!(
            "Choose an existing {} or leave the field blank.",
            kind.noun()
        ))
        .into()),
        _ => Err(bad(
            info,
            format!("More than one {} is named \"{text}\".", kind.noun()),
            "Choose it from the list, or rename the duplicates.",
        )),
    }
}

/// Positions of items whose name equals `text`, ignoring case.
fn matching_names(items: &dyn ItemList, text: &str) -> Vec<usize> {
    let wanted = text.to_lowercase();
    items
        .names()
        .iter()
        .enumerate()
        .filter(|(_, name)| name.to_lowercase() == wanted)
        .map(|(i, _)| i)
        .collect()
}
