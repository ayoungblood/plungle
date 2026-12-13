//! The Anytone CPS's value spellings: what each CSV cell says, and how to write it back.
//!
//! Parsers return `Err(sentence)` describing what is wrong, for the caller to turn into a
//! diagnostic. See docs/radios/anytone_x78.md for which spellings are verified.

use super::Dialect;
use crate::model::{CallType, FmSettings, TxPermit};
use crate::values::{CtcssTone, DcsCode, Frequency, Tone};

/// The `Channel Type` cell. The mixed types receive both analog and digital but transmit in the
/// mode named last in the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ChannelType {
    Analog,
    Digital,
    /// `A+D TX A` (inferred spelling).
    MixedTxAnalog,
    /// `D+A TX D` (inferred spelling).
    MixedTxDigital,
}

impl ChannelType {
    /// Whether the channel transmits digitally.
    pub(super) fn tx_digital(self) -> bool {
        matches!(self, ChannelType::Digital | ChannelType::MixedTxDigital)
    }

    pub(super) fn is_mixed(self) -> bool {
        matches!(
            self,
            ChannelType::MixedTxAnalog | ChannelType::MixedTxDigital
        )
    }

    pub(super) fn text(self) -> &'static str {
        match self {
            ChannelType::Analog => "A-Analog",
            ChannelType::Digital => "D-Digital",
            ChannelType::MixedTxAnalog => "A+D TX A",
            ChannelType::MixedTxDigital => "D+A TX D",
        }
    }
}

pub(super) fn parse_channel_type(text: &str) -> Result<ChannelType, String> {
    let t = text.trim();
    let lower = t.to_ascii_lowercase();
    match lower.as_str() {
        "a-analog" | "analog" | "analogue" => Ok(ChannelType::Analog),
        "d-digital" | "digital" => Ok(ChannelType::Digital),
        "a+d tx a" => Ok(ChannelType::MixedTxAnalog),
        "d+a tx d" => Ok(ChannelType::MixedTxDigital),
        _ => Err(format!("Channel Type \"{t}\" is not A-Analog or D-Digital")),
    }
}

/// `Transmit Power` in milliwatts, by the dialect's power names.
pub(super) fn parse_power(d: &Dialect, text: &str) -> Result<u32, String> {
    let t = text.trim();
    d.power_levels
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(t))
        .map(|(_, mw)| *mw)
        .ok_or_else(|| {
            let names: Vec<&str> = d.power_levels.iter().map(|(n, _)| *n).collect();
            format!("\"{t}\" is not one of {}", names.join(", "))
        })
}

/// `Busy Lock/TX Permit`: the analog (Busy Lock) and digital (TX Permit) options share a column.
pub(super) fn parse_permit(text: &str) -> Result<TxPermit, String> {
    let t = text.trim();
    let lower = t.to_ascii_lowercase();
    match lower.as_str() {
        "off" | "always" => Ok(TxPermit::Always),
        "channel free" | "channelfree" => Ok(TxPermit::ChannelFree),
        "different cdt" => Ok(TxPermit::DifferentTone),
        "same color code" => Ok(TxPermit::SameColorCode),
        "different color code" => Ok(TxPermit::DifferentColorCode),
        _ => Err(format!("\"{t}\" is not a Busy Lock/TX Permit value")),
    }
}

/// The cell for a TX permit on an analog or digital channel, and the permit actually written when
/// the channel type has no spelling for the requested one (the caller reports that). Analog
/// channels only know off / channel free / different CDT; digital ones always / channel free /
/// same or different color code. When a setting does not exist, the more restrictive
/// "channel free" is used (it never transmits over someone else).
pub(super) fn permit_cell(digital: bool, permit: TxPermit) -> (&'static str, TxPermit) {
    match (digital, permit) {
        (false, TxPermit::Always) => ("Off", TxPermit::Always),
        (false, TxPermit::DifferentTone) => ("Different CDT", TxPermit::DifferentTone),
        (false, TxPermit::ChannelFree) => ("Channel Free", TxPermit::ChannelFree),
        (false, _) => ("Channel Free", TxPermit::ChannelFree),
        (true, TxPermit::Always) => ("Always", TxPermit::Always),
        (true, TxPermit::ChannelFree) => ("ChannelFree", TxPermit::ChannelFree),
        (true, TxPermit::SameColorCode) => ("Same Color Code", TxPermit::SameColorCode),
        (true, TxPermit::DifferentColorCode) => {
            ("Different Color Code", TxPermit::DifferentColorCode)
        }
        (true, TxPermit::DifferentTone) => ("ChannelFree", TxPermit::ChannelFree),
    }
}

/// `Off`, a CTCSS frequency (`100.0`), or a DCS code (`D023N`).
pub(super) fn parse_tone(text: &str) -> Result<Option<Tone>, String> {
    let t = text.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("Off") {
        return Ok(None);
    }
    if t.starts_with(['D', 'd']) {
        return DcsCode::parse(t)
            .map(|c| Some(Tone::Dcs(c)))
            .map_err(|e| e.0);
    }
    CtcssTone::parse_hz(t)
        .map(|c| Some(Tone::Ctcss(c)))
        .map_err(|e| e.0)
}

/// Tones in the CPS's list that `CtcssTone::STANDARD` does not have: 62.5 Hz (not a standard tone).
const EXTRA_LIST_TONES: [u16; 1] = [625];
/// Custom CTCSS tones the CPS accepts (docs/radios/anytone_x78.md; from the legacy docs).
const CUSTOM_MIN_DHZ: u16 = 500;
const CUSTOM_MAX_DHZ: u16 = 2600;

/// Whether the CPS's drop-down list has this CTCSS tone (otherwise it is a "custom" tone).
pub(super) fn in_tone_list(tone: CtcssTone) -> bool {
    tone.is_standard() || EXTRA_LIST_TONES.contains(&tone.decihertz())
}

/// Whether the CPS can hold this tone at all: a list tone or a custom one of 50-260 Hz.
pub(super) fn tone_is_writable(tone: CtcssTone) -> bool {
    in_tone_list(tone) || (CUSTOM_MIN_DHZ..=CUSTOM_MAX_DHZ).contains(&tone.decihertz())
}

pub(super) fn tone_text(tone: Option<Tone>) -> String {
    match tone {
        None => "Off".to_string(),
        Some(Tone::Ctcss(t)) => t.format_hz(),
        Some(Tone::Dcs(c)) => c.format(),
    }
}

/// `12.5K` or `25K`.
pub(super) fn parse_bandwidth(text: &str) -> Result<Frequency, String> {
    let t = text.trim();
    let number = t.strip_suffix(['K', 'k']).unwrap_or(t);
    match Frequency::parse_khz(number) {
        Ok(f) if f == FmSettings::NARROW || f == FmSettings::WIDE => Ok(f),
        _ => Err(format!("\"{t}\" is not 12.5K or 25K")),
    }
}

pub(super) fn parse_call_type(text: &str) -> Result<CallType, String> {
    let t = text.trim();
    if t.eq_ignore_ascii_case("Group Call") {
        Ok(CallType::Group)
    } else if t.eq_ignore_ascii_case("Private Call") {
        Ok(CallType::Private)
    } else if t.eq_ignore_ascii_case("All Call") {
        Ok(CallType::AllCall)
    } else {
        Err(format!(
            "\"{t}\" is not Group Call, Private Call or All Call"
        ))
    }
}

pub(super) fn call_type_text(call_type: CallType) -> &'static str {
    match call_type {
        CallType::Group => "Group Call",
        CallType::Private => "Private Call",
        CallType::AllCall => "All Call",
    }
}

/// `On`/`Off`.
pub(super) fn parse_on_off(text: &str) -> Result<bool, String> {
    let t = text.trim();
    if t.eq_ignore_ascii_case("On") {
        Ok(true)
    } else if t.eq_ignore_ascii_case("Off") {
        Ok(false)
    } else {
        Err(format!("\"{t}\" is not On or Off"))
    }
}
