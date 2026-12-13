//! Changing a channel's mode.
//!
//! The new mode starts from defaults (FM 12.5 kHz, DMR slot 1 and color code 1). Settings that
//! only exist in the old mode are dropped and reported with their old values, and driver-specific
//! columns (which often depend on the mode) are cleared and reported, so nothing is lost silently
//! and Undo brings it all back.

use crate::diagnostics::{Code, Diagnostic, Diagnostics, ItemKind};
use crate::model::{AmSettings, Channel, DmrSettings, FmSettings, Mode, ModeKind, NameIndex};
use crate::values::{ColorCode, Squelch, Timeslot};

fn default_fm(squelch: Squelch) -> Mode {
    Mode::Fm(FmSettings {
        bandwidth: FmSettings::NARROW,
        squelch,
        rx_tone: None,
        tx_tone: None,
    })
}

fn default_dmr() -> DmrSettings {
    DmrSettings {
        timeslot: Timeslot::One,
        color_code: ColorCode::new(1).unwrap_or_default(),
        talkgroup: None,
        talkgroup_list: None,
        radio_id: None,
    }
}

/// The settings of `mode` that are lost when changing to `to`, as short phrases. Defaults are
/// not worth reporting for analog modes; for DMR the slot and color code always are.
fn dropped_settings(mode: &Mode, to: ModeKind, names: &NameIndex) -> Vec<String> {
    let mut dropped = Vec::new();
    // FM and AM both have a squelch level, which is carried over between them.
    let squelch_kept = matches!(to, ModeKind::Fm | ModeKind::Am) && mode.kind() != ModeKind::Dmr;
    let mut squelch = |s: Squelch| {
        if let (Squelch::Percent(p), false) = (s, squelch_kept) {
            dropped.push(format!("squelch {p}%"));
        }
    };
    match mode {
        Mode::Fm(fm) => {
            squelch(fm.squelch);
            if fm.bandwidth != FmSettings::NARROW {
                dropped.push(format!("bandwidth {}", fm.bandwidth));
            }
            if let Some(t) = fm.rx_tone {
                dropped.push(format!("RX tone {t}"));
            }
            if let Some(t) = fm.tx_tone {
                dropped.push(format!("TX tone {t}"));
            }
        }
        Mode::Am(am) => squelch(am.squelch),
        Mode::Dmr(dmr) => {
            dropped.push(format!("timeslot {}", u8::from(dmr.timeslot)));
            dropped.push(format!("color code {}", dmr.color_code.value()));
            let mut reference = |label: &str, kind: ItemKind, id: &Option<crate::model::Id>| {
                if let Some(id) = id {
                    let name = names.name(kind, id).unwrap_or(id.as_str());
                    dropped.push(format!("{label} \"{name}\""));
                }
            };
            reference("talkgroup", ItemKind::Talkgroup, &dmr.talkgroup);
            reference(
                "RX group list",
                ItemKind::TalkgroupList,
                &dmr.talkgroup_list,
            );
            reference("radio ID", ItemKind::RadioId, &dmr.radio_id);
        }
    }
    dropped
}

/// Converts `channel` to `to` (nothing happens if it is already in that mode).
pub(crate) fn change_mode(
    channel: &mut Channel,
    to: ModeKind,
    names: &NameIndex,
    diags: &mut Diagnostics,
) {
    let from = channel.mode.kind();
    if from == to {
        return;
    }
    let dropped = dropped_settings(&channel.mode, to, names);
    let squelch = match &channel.mode {
        Mode::Fm(fm) => fm.squelch,
        Mode::Am(am) => am.squelch,
        Mode::Dmr(_) => Squelch::Default,
    };
    channel.mode = match to {
        ModeKind::Fm => default_fm(squelch),
        ModeKind::Am => Mode::Am(AmSettings { squelch }),
        ModeKind::Dmr => Mode::Dmr(default_dmr()),
    };

    let item = |d: Diagnostic| d.item(ItemKind::Channel, channel.id.as_str(), &channel.name);
    if !dropped.is_empty() {
        diags.push(item(
            Diagnostic::new(
                Code::ValuesDropped,
                format!(
                    "Changing \"{}\" from {from} to {to} dropped settings that only exist in {from}.",
                    channel.name
                ),
            )
            .field("mode")
            .help("Undo to bring them back.")
            .change(format!("{from}: {}", dropped.join(", ")), format!("{to} defaults")),
        ));
    }
    let extras: usize = channel.extras.values().map(|values| values.len()).sum();
    if extras > 0 {
        let drivers: Vec<&str> = channel.extras.keys().map(String::as_str).collect();
        diags.push(item(
            Diagnostic::new(
                Code::ExtrasCleared,
                format!(
                    "Cleared {extras} driver-specific values ({}) of \"{}\" because its mode changed.",
                    drivers.join(", "),
                    channel.name
                ),
            )
            .field("mode")
            .help("These are columns of the CPS that plungle does not model; exporting uses the CPS's defaults for them. Undo to bring them back.")
            .change(format!("{extras} values"), "none"),
        ));
    }
    channel.extras.clear();
}
