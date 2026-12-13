//! Reading and writing one field of one item.
//!
//! `*_value` returns `None` when the field does not apply to the item (a color code on an FM
//! channel); the `set_*` functions assume the caller already checked that.

use super::fields::FieldInfo;
use super::items::Item;
use super::value::{FieldValue, MAX_FREQUENCY_HZ, offset_text};
use super::view::Context;
use crate::diagnostics::{Code, Diagnostic, Fatal, ItemKind};
use crate::model::{
    CallType, Channel, DmrSettings, FmSettings, Mode, RadioId, Talkgroup, TxPermit,
};
use crate::values::{ColorCode, DmrNumber, Frequency, Timeslot, format_fixed};

// --- enum spellings ----------------------------------------------------------------------------

fn mode_key(mode: &Mode) -> &'static str {
    match mode {
        Mode::Fm(_) => "fm",
        Mode::Am(_) => "am",
        Mode::Dmr(_) => "dmr",
    }
}

fn permit_key(permit: TxPermit) -> &'static str {
    match permit {
        TxPermit::Always => "always",
        TxPermit::ChannelFree => "channel_free",
        TxPermit::DifferentTone => "different_tone",
        TxPermit::SameColorCode => "same_color_code",
        TxPermit::DifferentColorCode => "different_color_code",
    }
}

fn permit_from_key(key: &str) -> Option<TxPermit> {
    Some(match key {
        "always" => TxPermit::Always,
        "channel_free" => TxPermit::ChannelFree,
        "different_tone" => TxPermit::DifferentTone,
        "same_color_code" => TxPermit::SameColorCode,
        "different_color_code" => TxPermit::DifferentColorCode,
        _ => return None,
    })
}

fn call_type_key(call_type: CallType) -> &'static str {
    match call_type {
        CallType::Group => "group",
        CallType::Private => "private",
        CallType::AllCall => "all_call",
    }
}

fn call_type_from_key(key: &str) -> Option<CallType> {
    Some(match key {
        "group" => CallType::Group,
        "private" => CallType::Private,
        "all_call" => CallType::AllCall,
        _ => return None,
    })
}

/// "12.5" for 12.5 kHz, "25" for 25 kHz.
fn bandwidth_key(bandwidth: Frequency) -> String {
    format_fixed(bandwidth.hz(), 3, 0)
}

fn timeslot_key(slot: Timeslot) -> String {
    u8::from(slot).to_string()
}

fn signed_hz(f: Frequency) -> i64 {
    i64::try_from(f.hz()).unwrap_or(i64::MAX)
}

/// `rx + delta`, or `None` when that is zero or above the highest accepted frequency (the same
/// limits as a typed frequency).
fn usable_tx(rx: Frequency, delta: i64) -> Option<Frequency> {
    let hz = u64::try_from(signed_hz(rx).saturating_add(delta)).ok()?;
    (hz != 0 && hz <= MAX_FREQUENCY_HZ).then(|| Frequency::from_hz(hz))
}

// --- reading -----------------------------------------------------------------------------------

pub(crate) fn channel_value(ch: &Channel, info: &FieldInfo, ctx: &Context) -> Option<FieldValue> {
    if !info.applies_to(ch.mode.kind()) {
        return None;
    }
    let fm = match &ch.mode {
        Mode::Fm(fm) => Some(fm),
        _ => None,
    };
    let dmr = match &ch.mode {
        Mode::Dmr(dmr) => Some(dmr),
        _ => None,
    };
    Some(match info.key {
        "name" => FieldValue::Text(ch.name.clone()),
        "mode" => FieldValue::Enum(mode_key(&ch.mode).to_string()),
        "rx_frequency" => FieldValue::Freq(ch.rx_frequency),
        "tx_frequency" => FieldValue::Freq(ch.tx_frequency),
        "offset" => FieldValue::Offset(
            signed_hz(ch.tx_frequency).saturating_sub(signed_hz(ch.rx_frequency)),
        ),
        "power" => FieldValue::Power(ch.power),
        "bandwidth" => FieldValue::Enum(bandwidth_key(fm?.bandwidth)),
        "squelch" => FieldValue::Squelch(match &ch.mode {
            Mode::Fm(fm) => fm.squelch,
            Mode::Am(am) => am.squelch,
            Mode::Dmr(_) => return None,
        }),
        "rx_tone" => FieldValue::Tone(fm?.rx_tone),
        "tx_tone" => FieldValue::Tone(fm?.tx_tone),
        "timeslot" => FieldValue::Enum(timeslot_key(dmr?.timeslot)),
        "color_code" => FieldValue::Number(u32::from(dmr?.color_code.value())),
        "talkgroup" => FieldValue::Ref(dmr?.talkgroup.clone()),
        "talkgroup_list" => FieldValue::Ref(dmr?.talkgroup_list.clone()),
        "radio_id" => FieldValue::Ref(dmr?.radio_id.clone()),
        "rx_only" => FieldValue::Bool(ch.rx_only),
        "tx_permit" => FieldValue::Enum(permit_key(ch.tx_permit).to_string()),
        "tx_timeout" => FieldValue::Timeout(ch.tx_timeout),
        "scan_list" => FieldValue::Ref(ch.scan.scan_list.clone()),
        "skip_zone" => FieldValue::Bool(ch.scan.skip_zone),
        "skip_all" => FieldValue::Bool(ch.scan.skip_all),
        "zones" => FieldValue::Names(ctx.zones_of(&ch.id)),
        _ => return None,
    })
}

/// Zones, scan lists, and talkgroup lists have a name and calculated counts: members, and for
/// scan lists and talkgroup lists the channels using them (zones have no such column).
pub(crate) fn list_value<T: Item>(
    item: &T,
    member_count: usize,
    used_by: usize,
    info: &FieldInfo,
) -> Option<FieldValue> {
    match info.key {
        "name" => Some(FieldValue::Text(item.name().to_string())),
        "members" => Some(FieldValue::Count(member_count)),
        "used_by" => Some(FieldValue::Count(used_by)),
        _ => None,
    }
}

pub(crate) fn talkgroup_value(
    t: &Talkgroup,
    info: &FieldInfo,
    ctx: &Context,
) -> Option<FieldValue> {
    Some(match info.key {
        "name" => FieldValue::Text(t.name.clone()),
        "number" => FieldValue::Number(t.number.value()),
        "call_type" => FieldValue::Enum(call_type_key(t.call_type).to_string()),
        "alert" => FieldValue::Bool(t.alert),
        "used_by" => FieldValue::Count(ctx.uses(ItemKind::Talkgroup, &t.id)),
        _ => return None,
    })
}

pub(crate) fn radio_id_value(r: &RadioId, info: &FieldInfo) -> Option<FieldValue> {
    Some(match info.key {
        "name" => FieldValue::Text(r.name.clone()),
        "number" => FieldValue::Number(r.number.value()),
        _ => return None,
    })
}

// --- writing -----------------------------------------------------------------------------------

/// The parser always produces the variant that matches the field, so reaching this means a
/// field table and a setter disagree: a plungle bug, reported instead of panicking.
fn mismatch(info: &FieldInfo) -> Fatal {
    Diagnostic::new(
        Code::Internal,
        format!("plungle could not set the field \"{}\".", info.key),
    )
    .help("Please report this as a bug.")
    .into()
}

fn out_of_range(info: &FieldInfo, message: String) -> Fatal {
    Diagnostic::new(Code::InvalidEdit, message)
        .field(info.key)
        .into()
}

/// Sets one field of a channel (not `mode`, which converts the channel: see `mode.rs`).
pub(crate) fn set_channel(
    ch: &mut Channel,
    info: &FieldInfo,
    value: FieldValue,
) -> Result<(), Fatal> {
    match (info.key, value) {
        ("name", FieldValue::Text(s)) => ch.name = s,
        ("rx_frequency", FieldValue::Freq(f)) => {
            // TX keeps its distance from RX, so a simplex channel stays simplex and a repeater
            // keeps its offset. The caller reports the TX change.
            let delta = signed_hz(ch.tx_frequency).saturating_sub(signed_hz(ch.rx_frequency));
            let tx = usable_tx(f, delta).ok_or_else(|| {
                out_of_range(
                    info,
                    format!(
                        "Moving the receive frequency to {f} would keep the offset of {} MHz, which gives a transmit frequency that is not usable.",
                        offset_text(delta)
                    ),
                )
            })?;
            ch.rx_frequency = f;
            ch.tx_frequency = tx;
        }
        ("tx_frequency", FieldValue::Freq(f)) => ch.tx_frequency = f,
        ("offset", FieldValue::Offset(delta)) => {
            ch.tx_frequency = usable_tx(ch.rx_frequency, delta).ok_or_else(|| {
                out_of_range(
                    info,
                    format!(
                        "An offset of {} MHz from {} would give a transmit frequency that is not usable.",
                        offset_text(delta),
                        ch.rx_frequency
                    ),
                )
            })?;
        }
        ("power", FieldValue::Power(p)) => ch.power = p,
        ("tx_timeout", FieldValue::Timeout(t)) => ch.tx_timeout = t,
        ("rx_only", FieldValue::Bool(b)) => ch.rx_only = b,
        ("tx_permit", FieldValue::Enum(v)) => {
            ch.tx_permit = permit_from_key(&v).ok_or_else(|| mismatch(info))?;
        }
        ("scan_list", FieldValue::Ref(id)) => ch.scan.scan_list = id,
        ("skip_zone", FieldValue::Bool(b)) => ch.scan.skip_zone = b,
        ("skip_all", FieldValue::Bool(b)) => ch.scan.skip_all = b,
        ("squelch", FieldValue::Squelch(s)) => match &mut ch.mode {
            Mode::Fm(fm) => fm.squelch = s,
            Mode::Am(am) => am.squelch = s,
            Mode::Dmr(_) => {}
        },
        (key, value) => match &mut ch.mode {
            Mode::Fm(fm) => set_fm(fm, info, key, value)?,
            Mode::Dmr(dmr) => set_dmr(dmr, info, key, value)?,
            Mode::Am(_) => {}
        },
    }
    Ok(())
}

fn set_fm(
    fm: &mut FmSettings,
    info: &FieldInfo,
    key: &str,
    value: FieldValue,
) -> Result<(), Fatal> {
    match (key, value) {
        ("bandwidth", FieldValue::Enum(v)) => {
            fm.bandwidth = Frequency::parse_khz(&v).map_err(|_| mismatch(info))?;
        }
        ("rx_tone", FieldValue::Tone(t)) => fm.rx_tone = t,
        ("tx_tone", FieldValue::Tone(t)) => fm.tx_tone = t,
        // A DMR-only field on an FM channel: the caller skips these as "does not apply".
        _ => {}
    }
    Ok(())
}

fn set_dmr(
    dmr: &mut DmrSettings,
    info: &FieldInfo,
    key: &str,
    value: FieldValue,
) -> Result<(), Fatal> {
    match (key, value) {
        ("timeslot", FieldValue::Enum(v)) => {
            let n: u8 = v.parse().map_err(|_| mismatch(info))?;
            dmr.timeslot = Timeslot::try_from(n).map_err(|_| mismatch(info))?;
        }
        ("color_code", FieldValue::Number(n)) => {
            let n = u8::try_from(n).map_err(|_| mismatch(info))?;
            dmr.color_code = ColorCode::new(n).map_err(|e| out_of_range(info, e.to_string()))?;
        }
        ("talkgroup", FieldValue::Ref(id)) => dmr.talkgroup = id,
        ("talkgroup_list", FieldValue::Ref(id)) => dmr.talkgroup_list = id,
        ("radio_id", FieldValue::Ref(id)) => dmr.radio_id = id,
        _ => {}
    }
    Ok(())
}

/// Sets the name of any item.
pub(crate) fn set_name<T: Item>(
    item: &mut T,
    info: &FieldInfo,
    value: FieldValue,
) -> Result<(), Fatal> {
    match (info.key, value) {
        ("name", FieldValue::Text(s)) => {
            item.set_name(s);
            Ok(())
        }
        _ => Err(mismatch(info)),
    }
}

pub(crate) fn set_talkgroup(
    t: &mut Talkgroup,
    info: &FieldInfo,
    value: FieldValue,
) -> Result<(), Fatal> {
    match (info.key, value) {
        ("name", FieldValue::Text(s)) => t.name = s,
        ("number", FieldValue::Number(n)) => {
            t.number = DmrNumber::new(n).map_err(|e| out_of_range(info, e.to_string()))?;
        }
        ("call_type", FieldValue::Enum(v)) => {
            t.call_type = call_type_from_key(&v).ok_or_else(|| mismatch(info))?;
        }
        ("alert", FieldValue::Bool(b)) => t.alert = b,
        _ => return Err(mismatch(info)),
    }
    Ok(())
}

pub(crate) fn set_radio_id(
    r: &mut RadioId,
    info: &FieldInfo,
    value: FieldValue,
) -> Result<(), Fatal> {
    match (info.key, value) {
        ("name", FieldValue::Text(s)) => r.name = s,
        ("number", FieldValue::Number(n)) => {
            r.number = DmrNumber::new(n).map_err(|e| out_of_range(info, e.to_string()))?;
        }
        _ => return Err(mismatch(info)),
    }
    Ok(())
}
