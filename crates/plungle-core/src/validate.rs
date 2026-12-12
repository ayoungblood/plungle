//! Codeplug validation: generic checks, bandplan checks, and target driver limits.
//!
//! Validation only reports; it never changes the codeplug. Every diagnostic names the item and
//! field it is about so front-ends can point at it, and has a help text where there is a clear
//! action. Messages are written for radio operators.

use std::collections::{HashMap, HashSet};

use crate::bandplan::{Band, Bandplan, Service};
use crate::diagnostics::{Code, Diagnostic, Diagnostics, ItemKind};
use crate::drivers::Limits;
use crate::model::{Channel, Codeplug, Id, Mode, ModeKind};
use crate::values::Frequency;

/// Validates a codeplug (REQUIREMENTS R-VAL-01..03). With `limits`, also checks that the codeplug
/// fits the target driver; `target_name` is used in messages ("... allows 16 characters on
/// OpenGD77 CPS").
pub fn validate(
    codeplug: &Codeplug,
    bandplan: &Bandplan,
    limits: Option<(&Limits, &str)>,
) -> Diagnostics {
    let mut diags = Diagnostics::new();
    diags.push(bandplan_in_use(bandplan));

    check_not_empty(codeplug, &mut diags);
    check_names(codeplug, &mut diags);
    check_empty_lists(codeplug, &mut diags);
    check_references(codeplug, &mut diags);
    for channel in &codeplug.channels {
        check_channel_bands(channel, bandplan, &mut diags);
    }
    if let Some((limits, target)) = limits {
        check_limits(codeplug, limits, target, &mut diags);
    }
    diags
}

/// Checks only that the codeplug fits a target driver's limits (modes, frequency ranges, counts,
/// name lengths, list sizes). Used before generating, after [`validate`] already ran on import,
/// so the conversion report lists only target-specific problems.
pub fn validate_target(codeplug: &Codeplug, limits: &Limits, target_name: &str) -> Diagnostics {
    let mut diags = Diagnostics::new();
    check_limits(codeplug, limits, target_name, &mut diags);
    diags
}

/// Every item's kind, id, and name, so checks that apply to all kinds are written once.
fn all_items(codeplug: &Codeplug) -> Vec<(ItemKind, &Id, &str)> {
    let mut items = Vec::new();
    let c = &codeplug.channels;
    items.extend(
        c.iter()
            .map(|i| (ItemKind::Channel, &i.id, i.name.as_str())),
    );
    let z = &codeplug.zones;
    items.extend(z.iter().map(|i| (ItemKind::Zone, &i.id, i.name.as_str())));
    let s = &codeplug.scan_lists;
    items.extend(
        s.iter()
            .map(|i| (ItemKind::ScanList, &i.id, i.name.as_str())),
    );
    let t = &codeplug.talkgroups;
    items.extend(
        t.iter()
            .map(|i| (ItemKind::Talkgroup, &i.id, i.name.as_str())),
    );
    let l = &codeplug.talkgroup_lists;
    items.extend(
        l.iter()
            .map(|i| (ItemKind::TalkgroupList, &i.id, i.name.as_str())),
    );
    let r = &codeplug.radio_ids;
    items.extend(
        r.iter()
            .map(|i| (ItemKind::RadioId, &i.id, i.name.as_str())),
    );
    items
}

/// "channels", "scan lists", ...
fn plural(kind: ItemKind) -> String {
    format!("{}s", kind.noun())
}

// --- bandplan notice ---------------------------------------------------------------------------

fn bandplan_in_use(bandplan: &Bandplan) -> Diagnostic {
    let source = match &bandplan.source {
        Some(source) => format!(" (source: {source})"),
        None => String::new(),
    };
    Diagnostic::new(
        Code::BandplanInUse,
        format!(
            "Frequencies were checked against the bandplan \"{}\"{source}.",
            bandplan.name
        ),
    )
    .help("To use a different bandplan, load your own bandplan file (web page: Settings; command line: --bandplan).")
}

// --- generic checks ----------------------------------------------------------------------------

fn check_not_empty(codeplug: &Codeplug, diags: &mut Diagnostics) {
    if codeplug.channels.is_empty() {
        diags.push(
            Diagnostic::new(Code::NoChannels, "The codeplug has no channels.")
                .field("channels")
                .help("Check that you exported the channels from the CPS and selected all the files of the export."),
        );
    }
}

/// Empty names (every kind) and duplicate names within a kind.
fn check_names(codeplug: &Codeplug, diags: &mut Diagnostics) {
    let items = all_items(codeplug);

    for (kind, id, name) in &items {
        if name.trim().is_empty() {
            diags.push(
                Diagnostic::new(Code::EmptyName, format!("A {} has no name.", kind.noun()))
                    .item(*kind, id.as_str(), *name)
                    .field("name")
                    .help("Give it a name; most radios and CPS programs need one to show it."),
            );
        }
    }

    // Count how often each (kind, name) occurs, then report each repeated name once, at its
    // first occurrence. References use ids, so duplicates are harmless inside plungle but
    // confusing on the radio. Empty names are already reported above.
    let mut counts: HashMap<(ItemKind, &str), usize> = HashMap::new();
    for (kind, _, name) in &items {
        if !name.trim().is_empty() {
            *counts.entry((*kind, *name)).or_insert(0) += 1;
        }
    }
    let mut reported: HashSet<(ItemKind, &str)> = HashSet::new();
    for (kind, id, name) in &items {
        let count = counts.get(&(*kind, *name)).copied().unwrap_or(0);
        if count > 1 && reported.insert((*kind, *name)) {
            diags.push(
                Diagnostic::new(
                    Code::DuplicateName,
                    format!("{count} {} are named \"{name}\".", plural(*kind)),
                )
                .item(*kind, id.as_str(), *name)
                .field("name")
                .help(format!(
                    "Rename all but one so you can tell them apart on the radio; {} with the same name can also be left out or confused when importing into some CPS programs.",
                    plural(*kind)
                )),
            );
        }
    }
}

/// Zones, scan lists, and talkgroup lists with nothing in them.
fn check_empty_lists(codeplug: &Codeplug, diags: &mut Diagnostics) {
    let mut report =
        |kind: ItemKind, id: &Id, name: &str, field: &str, members: &str, empty: bool| {
            if empty {
                diags.push(
                    Diagnostic::new(
                        Code::EmptyList,
                        format!("The {} \"{name}\" has no {members}.", kind.noun()),
                    )
                    .item(kind, id.as_str(), name)
                    .field(field)
                    .help(format!(
                        "Add {members} to it, or delete it; an empty {} does nothing on the radio.",
                        kind.noun()
                    )),
                );
            }
        };
    for z in &codeplug.zones {
        report(
            ItemKind::Zone,
            &z.id,
            &z.name,
            "channels",
            "channels",
            z.channels.is_empty(),
        );
    }
    for s in &codeplug.scan_lists {
        report(
            ItemKind::ScanList,
            &s.id,
            &s.name,
            "channels",
            "channels",
            s.channels.is_empty(),
        );
    }
    for l in &codeplug.talkgroup_lists {
        report(
            ItemKind::TalkgroupList,
            &l.id,
            &l.name,
            "talkgroups",
            "talkgroups",
            l.talkgroups.is_empty(),
        );
    }
}

/// Every reference by id must name an item that exists.
fn check_references(codeplug: &Codeplug, diags: &mut Diagnostics) {
    let channels: HashSet<&Id> = codeplug.channels.iter().map(|i| &i.id).collect();
    let scan_lists: HashSet<&Id> = codeplug.scan_lists.iter().map(|i| &i.id).collect();
    let talkgroups: HashSet<&Id> = codeplug.talkgroups.iter().map(|i| &i.id).collect();
    let talkgroup_lists: HashSet<&Id> = codeplug.talkgroup_lists.iter().map(|i| &i.id).collect();
    let radio_ids: HashSet<&Id> = codeplug.radio_ids.iter().map(|i| &i.id).collect();

    // `owner` is the item holding the reference, `field` the field it is in, and `target_kind`
    // what it points at.
    let mut check = |owner: (ItemKind, &Id, &str),
                     field: &str,
                     target_kind: ItemKind,
                     target: &Id,
                     existing: &HashSet<&Id>| {
        if !existing.contains(target) {
            let (kind, id, name) = owner;
            diags.push(
                Diagnostic::new(
                    Code::DanglingReference,
                    format!(
                        "The {} \"{name}\" refers to the {} \"{target}\", which is not in the codeplug.",
                        kind.noun(),
                        target_kind.noun()
                    ),
                )
                .item(kind, id.as_str(), name)
                .field(field)
                .help(format!(
                    "Remove the reference, or add the missing {} (or fix its id in the JSON file).",
                    target_kind.noun()
                )),
            );
        }
    };

    for z in &codeplug.zones {
        for c in &z.channels {
            check(
                (ItemKind::Zone, &z.id, &z.name),
                "channels",
                ItemKind::Channel,
                c,
                &channels,
            );
        }
    }
    for s in &codeplug.scan_lists {
        for c in &s.channels {
            check(
                (ItemKind::ScanList, &s.id, &s.name),
                "channels",
                ItemKind::Channel,
                c,
                &channels,
            );
        }
    }
    for l in &codeplug.talkgroup_lists {
        for t in &l.talkgroups {
            check(
                (ItemKind::TalkgroupList, &l.id, &l.name),
                "talkgroups",
                ItemKind::Talkgroup,
                t,
                &talkgroups,
            );
        }
    }
    for c in &codeplug.channels {
        let owner = (ItemKind::Channel, &c.id, c.name.as_str());
        if let Some(list) = &c.scan.scan_list {
            check(owner, "scan_list", ItemKind::ScanList, list, &scan_lists);
        }
        if let Mode::Dmr(dmr) = &c.mode {
            if let Some(t) = &dmr.talkgroup {
                check(owner, "talkgroup", ItemKind::Talkgroup, t, &talkgroups);
            }
            if let Some(l) = &dmr.talkgroup_list {
                check(
                    owner,
                    "talkgroup_list",
                    ItemKind::TalkgroupList,
                    l,
                    &talkgroup_lists,
                );
            }
            if let Some(r) = &dmr.radio_id {
                check(owner, "radio_id", ItemKind::RadioId, r, &radio_ids);
            }
        }
    }
}

// --- bandplan checks ---------------------------------------------------------------------------

/// Checks one channel's frequencies against the bandplan. Receive-only channels are exempt from
/// the transmit checks (their transmit frequency is only kept because CPS programs keep it).
fn check_channel_bands(channel: &Channel, bandplan: &Bandplan, diags: &mut Diagnostics) {
    let name = channel.name.as_str();
    let item = |d: Diagnostic, field: &str| {
        d.item(ItemKind::Channel, channel.id.as_str(), name)
            .field(field)
    };

    let rx_band = bandplan.band_for(channel.rx_frequency);
    if rx_band.is_none() {
        diags.push(item(
            Diagnostic::new(
                Code::RxOutsideBands,
                format!(
                    "The channel \"{name}\" receives on {}, which is not in any band of the bandplan.",
                    channel.rx_frequency
                ),
            )
            .help("This is fine for listening to services the bandplan does not list. Otherwise check the frequency for a typo."),
            "rx_frequency",
        ));
    }
    if channel.rx_only {
        return;
    }

    let tx = channel.tx_frequency;
    let Some(tx_band) = bandplan.band_for(tx) else {
        diags.push(item(
            Diagnostic::new(
                Code::TxOutsideBands,
                format!(
                    "The channel \"{name}\" transmits on {tx}, which is not in any band of the bandplan \"{}\".",
                    bandplan.name
                ),
            )
            .help("Check the frequency for a typo. If you are licensed to transmit there, add the band to your bandplan file; otherwise set the channel to receive-only."),
            "tx_frequency",
        ));
        return;
    };

    if tx_band.service != Service::Amateur {
        diags.push(item(
            not_amateur_diagnostic(name, tx, tx_band),
            "tx_frequency",
        ));
    }

    let Some(rx_band) = rx_band else { return };
    if !std::ptr::eq(rx_band, tx_band) {
        diags.push(item(
            Diagnostic::new(
                Code::Crossband,
                format!(
                    "The channel \"{name}\" is crossband: it receives in {} ({}) and transmits in {} ({tx}).",
                    rx_band.name, channel.rx_frequency, tx_band.name
                ),
            )
            .help("This is normal for crossband repeaters and satellites. Otherwise check both frequencies."),
            "tx_frequency",
        ));
    } else if tx != channel.rx_frequency && !tx_band.repeater_offsets.is_empty() {
        let offset = tx.abs_diff(channel.rx_frequency);
        if !tx_band.repeater_offsets.contains(&offset) {
            let usual: Vec<String> = tx_band
                .repeater_offsets
                .iter()
                .map(|o| o.to_string())
                .collect();
            diags.push(item(
                Diagnostic::new(
                    Code::UnusualOffset,
                    format!(
                        "The channel \"{name}\" transmits {offset} away from its receive frequency, but the usual repeater {} in {} {} {}.",
                        if usual.len() == 1 { "offset" } else { "offsets" },
                        tx_band.name,
                        if usual.len() == 1 { "is" } else { "are" },
                        usual.join(" or ")
                    ),
                )
                .help("Check the repeater's listing: some repeaters do use other offsets. If the frequencies are right, ignore this."),
                "tx_frequency",
            ));
        }
    }
}

/// The warning for transmitting in a band that is not amateur, worded for the service.
fn not_amateur_diagnostic(name: &str, tx: Frequency, band: &Band) -> Diagnostic {
    let (what, help) = match band.service {
        Service::Murs => (
            "MURS is not an amateur band. MURS radios must be type-accepted for MURS, and most amateur radios may not transmit on it".to_string(),
            "Set the channel to receive-only, or program a MURS-certified radio.",
        ),
        Service::Frs => (
            "FRS is not an amateur band. FRS radios must be type-accepted; most amateur radios may not transmit on FRS".to_string(),
            "Set the channel to receive-only, or use an FRS-certified radio.",
        ),
        Service::Gmrs => (
            format!(
                "{} is not an amateur band. GMRS requires a GMRS license, and FRS radios must be type-accepted; most amateur radios may not transmit on FRS",
                band.name
            ),
            "Set the channel to receive-only, unless you hold a GMRS license and the radio is allowed on GMRS.",
        ),
        Service::Amateur | Service::Other => (
            format!(
                "{} is not an amateur band; you need the right license or authorization to transmit there",
                band.name
            ),
            "Set the channel to receive-only unless you are authorized to transmit on this frequency.",
        ),
    };
    Diagnostic::new(
        Code::TxNotAmateur,
        format!(
            "The channel \"{name}\" transmits on {tx}, in {}. {what}.",
            band.name
        ),
    )
    .help(help)
}

// --- target driver limits ----------------------------------------------------------------------

fn check_limits(codeplug: &Codeplug, limits: &Limits, target: &str, diags: &mut Diagnostics) {
    check_counts(codeplug, limits, target, diags);
    check_name_lengths(codeplug, limits, target, diags);
    check_list_sizes(codeplug, limits, target, diags);
    for channel in &codeplug.channels {
        check_channel_limits(channel, limits, target, diags);
    }
}

/// Mode and frequency range of one channel.
fn check_channel_limits(channel: &Channel, limits: &Limits, target: &str, diags: &mut Diagnostics) {
    let name = channel.name.as_str();
    let item = |d: Diagnostic, field: &str| {
        d.item(ItemKind::Channel, channel.id.as_str(), name)
            .field(field)
    };

    // An empty list means the driver doesn't say, so nothing is checked.
    let mode = channel.mode.kind();
    if !limits.modes.is_empty() && !limits.modes.contains(&mode) {
        let supported: Vec<String> = limits.modes.iter().map(ModeKind::to_string).collect();
        diags.push(item(
            Diagnostic::new(
                Code::ModeUnsupported,
                format!(
                    "The channel \"{name}\" uses {mode}, which {target} does not support (it supports {}).",
                    supported.join(", ")
                ),
            )
            .help("The channel will be left out when you export for this radio. Choose a different target, or remove the channel."),
            "mode",
        ));
    }

    if limits.frequency_ranges.is_empty() {
        return;
    }
    let in_range = |f: Frequency| {
        limits
            .frequency_ranges
            .iter()
            .any(|(lo, hi)| *lo <= f && f <= *hi)
    };
    let ranges: Vec<String> = limits
        .frequency_ranges
        .iter()
        .map(|(lo, hi)| format!("{lo} to {hi}"))
        .collect();
    let ranges = ranges.join(", ");
    // A receive-only channel never transmits, so its transmit frequency doesn't matter.
    let mut frequencies = vec![("receives", "rx_frequency", channel.rx_frequency)];
    if !channel.rx_only {
        frequencies.push(("transmits", "tx_frequency", channel.tx_frequency));
    }
    for (verb, field, frequency) in frequencies {
        if !in_range(frequency) {
            diags.push(item(
                Diagnostic::new(
                    Code::FrequencyUnsupported,
                    format!(
                        "The channel \"{name}\" {verb} on {frequency}, which {target} cannot use (it covers {ranges})."
                    ),
                )
                .help("The channel will be left out when you export for this radio. Check the frequency, or choose a radio that covers it."),
                field,
            ));
        }
    }
}

/// More items of a kind than the target holds. One diagnostic per kind.
fn check_counts(codeplug: &Codeplug, limits: &Limits, target: &str, diags: &mut Diagnostics) {
    let counts = codeplug.counts();
    let checks = [
        (
            ItemKind::Channel,
            "channels",
            counts.channels,
            limits.channels,
        ),
        (ItemKind::Zone, "zones", counts.zones, limits.zones),
        (
            ItemKind::ScanList,
            "scan_lists",
            counts.scan_lists,
            limits.scan_lists,
        ),
        (
            ItemKind::Talkgroup,
            "talkgroups",
            counts.talkgroups,
            limits.talkgroups,
        ),
        (
            ItemKind::TalkgroupList,
            "talkgroup_lists",
            counts.talkgroup_lists,
            limits.talkgroup_lists,
        ),
        (
            ItemKind::RadioId,
            "radio_ids",
            counts.radio_ids,
            limits.radio_ids,
        ),
    ];
    for (kind, field, count, max) in checks {
        let Some(max) = max else { continue };
        if count > max {
            let extra = count - max;
            let things = plural(kind);
            diags.push(
                Diagnostic::new(
                    Code::CountExceeded,
                    format!(
                        "The codeplug has {count} {things}, but {target} holds at most {max}. {extra} will not fit and will be left out."
                    ),
                )
                .field(field)
                .help(format!(
                    "Remove at least {extra} {things} (or send them to a second codeplug) before exporting, so you choose which ones are kept."
                )),
            );
        }
    }
}

/// The target's name length limit for a kind of item.
fn name_limit(limits: &Limits, kind: ItemKind) -> Option<usize> {
    match kind {
        ItemKind::Channel => limits.channel_name_len,
        ItemKind::Zone => limits.zone_name_len,
        ItemKind::ScanList => limits.scan_list_name_len,
        ItemKind::Talkgroup => limits.talkgroup_name_len,
        ItemKind::TalkgroupList => limits.talkgroup_list_name_len,
        ItemKind::RadioId => limits.radio_id_name_len,
        ItemKind::Band => None,
    }
}

fn check_name_lengths(codeplug: &Codeplug, limits: &Limits, target: &str, diags: &mut Diagnostics) {
    for (kind, id, name) in all_items(codeplug) {
        let Some(max) = name_limit(limits, kind) else {
            continue;
        };
        let length = name.chars().count();
        if length > max {
            // What a driver would most likely keep; shown so the user can decide to rename.
            let shortened: String = name
                .chars()
                .take(max)
                .collect::<String>()
                .trim_end()
                .to_string();
            diags.push(
                Diagnostic::new(
                    Code::NameTooLong,
                    format!(
                        "The {} name \"{name}\" has {length} characters, but {target} allows {max}.",
                        kind.noun()
                    ),
                )
                .item(kind, id.as_str(), name)
                .field("name")
                .change(name, shortened)
                .help(format!(
                    "Shorten the name to {max} characters yourself, or let plungle shorten it when exporting."
                )),
            );
        }
    }
}

/// Lists (zones, scan lists, talkgroup lists) with more members than the target allows.
fn check_list_sizes(codeplug: &Codeplug, limits: &Limits, target: &str, diags: &mut Diagnostics) {
    let mut report = |kind: ItemKind,
                      id: &Id,
                      name: &str,
                      field: &str,
                      members: &str,
                      count: usize,
                      max: Option<usize>| {
        let Some(max) = max else { return };
        if count > max {
            let extra = count - max;
            diags.push(
                Diagnostic::new(
                    Code::ListTooLong,
                    format!(
                        "The {} \"{name}\" has {count} {members}, but {target} allows {max} per {}. The last {extra} will be left out.",
                        kind.noun(),
                        kind.noun()
                    ),
                )
                .item(kind, id.as_str(), name)
                .field(field)
                .help(format!(
                    "Split the {} into two, or remove {extra} {members}.",
                    kind.noun()
                )),
            );
        }
    };
    for z in &codeplug.zones {
        let n = z.channels.len();
        report(
            ItemKind::Zone,
            &z.id,
            &z.name,
            "channels",
            "channels",
            n,
            limits.channels_per_zone,
        );
    }
    for s in &codeplug.scan_lists {
        let n = s.channels.len();
        let max = limits.channels_per_scan_list;
        report(
            ItemKind::ScanList,
            &s.id,
            &s.name,
            "channels",
            "channels",
            n,
            max,
        );
    }
    for l in &codeplug.talkgroup_lists {
        let n = l.talkgroups.len();
        let max = limits.talkgroups_per_list;
        report(
            ItemKind::TalkgroupList,
            &l.id,
            &l.name,
            "talkgroups",
            "talkgroups",
            n,
            max,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostics::Severity;
    use crate::model::{
        AmSettings, ChannelScan, DmrSettings, Extras, FmSettings, RadioId, ScanList, Talkgroup,
        TalkgroupList, TxPermit, Zone,
    };
    use crate::values::{DmrNumber, Power, Squelch, Timeout};

    fn mhz(text: &str) -> Frequency {
        Frequency::parse_mhz(text).unwrap()
    }

    fn fm_mode() -> Mode {
        Mode::Fm(FmSettings {
            bandwidth: FmSettings::WIDE,
            squelch: Squelch::Default,
            rx_tone: None,
            tx_tone: None,
        })
    }

    fn channel(name: &str, rx: &str, tx: &str) -> Channel {
        Channel {
            id: Id::new(name.to_lowercase().replace(' ', "-")),
            name: name.to_string(),
            rx_frequency: mhz(rx),
            tx_frequency: mhz(tx),
            rx_only: false,
            power: Power::default(),
            tx_timeout: Timeout::default(),
            tx_permit: TxPermit::Always,
            scan: ChannelScan::default(),
            mode: fm_mode(),
            provenance: None,
            extras: Extras::new(),
        }
    }

    fn simplex(name: &str, freq: &str) -> Channel {
        channel(name, freq, freq)
    }

    fn codeplug(channels: Vec<Channel>) -> Codeplug {
        Codeplug {
            channels,
            ..Codeplug::default()
        }
    }

    fn zone(name: &str, channels: &[&str]) -> Zone {
        Zone {
            id: Id::new(name.to_lowercase()),
            name: name.to_string(),
            channels: channels.iter().map(|c| Id::new(*c)).collect(),
            provenance: None,
            extras: Extras::new(),
        }
    }

    fn talkgroup(name: &str, number: u32) -> Talkgroup {
        Talkgroup {
            id: Id::new(name.to_lowercase()),
            name: name.to_string(),
            number: DmrNumber::new(number).unwrap(),
            call_type: Default::default(),
            alert: false,
            provenance: None,
            extras: Extras::new(),
        }
    }

    /// Validates against the default US bandplan, without the "bandplan in use" notice.
    fn check(codeplug: &Codeplug) -> Vec<Diagnostic> {
        validate(codeplug, &Bandplan::default_us(), None)
            .into_iter()
            .filter(|d| d.code != Code::BandplanInUse)
            .collect()
    }

    fn codes(diags: &[Diagnostic]) -> Vec<Code> {
        diags.iter().map(|d| d.code).collect()
    }

    fn only(diags: Vec<Diagnostic>) -> Diagnostic {
        assert_eq!(diags.len(), 1, "expected one diagnostic: {diags:#?}");
        diags.into_iter().next().unwrap()
    }

    // --- generic ---

    #[test]
    fn bandplan_in_use_notice_comes_first_and_names_the_plan() {
        let diags = validate(
            &codeplug(vec![simplex("Calling", "146.52")]),
            &Bandplan::default_us(),
            None,
        );
        let first = diags.iter().next().unwrap();
        assert_eq!(first.code, Code::BandplanInUse);
        assert_eq!(first.severity, Severity::Info);
        assert!(first.message.contains("United States"));
        assert!(first.message.contains("47 CFR"));
        assert_eq!(diags.len(), 1);
    }

    #[test]
    fn clean_codeplug_has_no_findings() {
        let mut cp = codeplug(vec![
            simplex("Calling", "146.52"),
            channel("Repeater", "146.94", "146.34"),
            channel("Repeater Plus", "147.00", "147.60"),
            channel("Rptr 70cm", "443.00", "448.00"),
        ]);
        cp.zones.push(zone("Local", &["calling"]));
        assert_eq!(check(&cp), vec![]);
    }

    #[test]
    fn empty_codeplug_has_no_channels_error() {
        let diag = only(check(&Codeplug::default()));
        assert_eq!(diag.code, Code::NoChannels);
        assert_eq!(diag.severity, Severity::Error);
        assert!(diag.help.is_some());
    }

    #[test]
    fn empty_names_for_every_kind() {
        let mut cp = codeplug(vec![simplex("  ", "146.52")]);
        cp.zones.push(zone("", &["--"]));
        cp.scan_lists.push(ScanList {
            id: Id::new("s"),
            name: String::new(),
            channels: vec![Id::new("  ")],
            provenance: None,
            extras: Extras::new(),
        });
        cp.talkgroups.push(talkgroup("", 1));
        cp.talkgroup_lists.push(TalkgroupList {
            id: Id::new("tgl"),
            name: String::new(),
            talkgroups: vec![Id::new("")],
            provenance: None,
            extras: Extras::new(),
        });
        cp.radio_ids.push(RadioId {
            id: Id::new("r"),
            name: String::new(),
            number: DmrNumber::new(3_120_000).unwrap(),
            provenance: None,
            extras: Extras::new(),
        });
        let found = check(&cp);
        let empty: Vec<ItemKind> = found
            .iter()
            .filter(|d| d.code == Code::EmptyName)
            .map(|d| d.location.item.as_ref().unwrap().kind)
            .collect();
        assert_eq!(
            empty,
            vec![
                ItemKind::Channel,
                ItemKind::Zone,
                ItemKind::ScanList,
                ItemKind::Talkgroup,
                ItemKind::TalkgroupList,
                ItemKind::RadioId
            ]
        );
        let first = found.iter().find(|d| d.code == Code::EmptyName).unwrap();
        assert_eq!(first.location.field.as_deref(), Some("name"));
        assert_eq!(first.severity, Severity::Error);
    }

    #[test]
    fn duplicate_names_are_reported_once_per_name_per_kind() {
        let mut one = simplex("Dup", "146.52");
        one.id = Id::new("a");
        let mut two = simplex("Dup", "146.55");
        two.id = Id::new("b");
        let mut three = simplex("Dup", "146.58");
        three.id = Id::new("c");
        let mut cp = codeplug(vec![one, two, three, simplex("Unique", "147.42")]);
        // A zone with the same name as a channel is not a duplicate.
        cp.zones.push(zone("Dup", &["a"]));
        let diag = only(check(&cp));
        assert_eq!(diag.code, Code::DuplicateName);
        assert_eq!(diag.severity, Severity::Warning);
        assert!(
            diag.message.starts_with("3 channels are named \"Dup\""),
            "{}",
            diag.message
        );
        let item = diag.location.item.unwrap();
        assert_eq!((item.kind, item.id.as_str()), (ItemKind::Channel, "a"));
    }

    #[test]
    fn empty_names_are_not_also_duplicates() {
        let mut a = simplex("", "146.52");
        a.id = Id::new("a");
        let mut b = simplex("", "146.55");
        b.id = Id::new("b");
        let found = check(&codeplug(vec![a, b]));
        assert_eq!(codes(&found), vec![Code::EmptyName, Code::EmptyName]);
    }

    #[test]
    fn empty_lists_are_info() {
        let mut cp = codeplug(vec![simplex("Calling", "146.52")]);
        cp.zones.push(zone("Empty Zone", &[]));
        cp.scan_lists.push(ScanList {
            id: Id::new("scan"),
            name: "Empty Scan".into(),
            channels: vec![],
            provenance: None,
            extras: Extras::new(),
        });
        cp.talkgroup_lists.push(TalkgroupList {
            id: Id::new("tgl"),
            name: "Empty TGL".into(),
            talkgroups: vec![],
            provenance: None,
            extras: Extras::new(),
        });
        let found = check(&cp);
        assert_eq!(codes(&found), vec![Code::EmptyList; 3]);
        assert!(found.iter().all(|d| d.severity == Severity::Info));
        assert_eq!(
            found[0].location.item.as_ref().unwrap().kind,
            ItemKind::Zone
        );
        assert_eq!(
            found[2].location.item.as_ref().unwrap().kind,
            ItemKind::TalkgroupList
        );
    }

    #[test]
    fn dangling_references_of_every_kind() {
        let mut dmr = simplex("Digital", "446.5");
        dmr.mode = Mode::Dmr(DmrSettings {
            talkgroup: Some(Id::new("missing-tg")),
            talkgroup_list: Some(Id::new("missing-list")),
            radio_id: Some(Id::new("missing-id")),
            ..DmrSettings::default()
        });
        let mut analog = simplex("Analog", "146.52");
        analog.scan.scan_list = Some(Id::new("missing-scan"));
        let mut cp = codeplug(vec![dmr, analog]);
        cp.zones.push(zone("Z", &["analog", "ghost"]));
        cp.scan_lists.push(ScanList {
            id: Id::new("s"),
            name: "S".into(),
            channels: vec![Id::new("ghost-2")],
            provenance: None,
            extras: Extras::new(),
        });
        cp.talkgroup_lists.push(TalkgroupList {
            id: Id::new("l"),
            name: "L".into(),
            talkgroups: vec![Id::new("ghost-tg")],
            provenance: None,
            extras: Extras::new(),
        });
        let found = check(&cp);
        assert!(
            found.iter().all(|d| d.code == Code::DanglingReference),
            "{found:#?}"
        );
        assert!(
            found
                .iter()
                .all(|d| d.severity == Severity::Error && d.help.is_some())
        );
        let fields: Vec<(ItemKind, &str)> = found
            .iter()
            .map(|d| {
                (
                    d.location.item.as_ref().unwrap().kind,
                    d.location.field.as_deref().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            fields,
            vec![
                (ItemKind::Zone, "channels"),
                (ItemKind::ScanList, "channels"),
                (ItemKind::TalkgroupList, "talkgroups"),
                (ItemKind::Channel, "talkgroup"),
                (ItemKind::Channel, "talkgroup_list"),
                (ItemKind::Channel, "radio_id"),
                (ItemKind::Channel, "scan_list"),
            ]
        );
        assert!(found[0].message.contains("\"ghost\""));
    }

    #[test]
    fn resolved_references_are_fine() {
        let mut dmr = simplex("Digital", "446.5");
        dmr.mode = Mode::Dmr(DmrSettings {
            talkgroup: Some(Id::new("local")),
            talkgroup_list: Some(Id::new("lst")),
            radio_id: Some(Id::new("me")),
            ..DmrSettings::default()
        });
        dmr.scan.scan_list = Some(Id::new("scan"));
        let mut cp = codeplug(vec![dmr]);
        cp.talkgroups.push(talkgroup("Local", 9));
        cp.talkgroup_lists.push(TalkgroupList {
            id: Id::new("lst"),
            name: "Lst".into(),
            talkgroups: vec![Id::new("local")],
            provenance: None,
            extras: Extras::new(),
        });
        cp.radio_ids.push(RadioId {
            id: Id::new("me"),
            name: "Me".into(),
            number: DmrNumber::new(3_120_000).unwrap(),
            provenance: None,
            extras: Extras::new(),
        });
        cp.scan_lists.push(ScanList {
            id: Id::new("scan"),
            name: "Scan".into(),
            channels: vec![Id::new("digital")],
            provenance: None,
            extras: Extras::new(),
        });
        assert_eq!(check(&cp), vec![]);
    }

    // --- bandplan ---

    #[test]
    fn tx_outside_bands_warns_and_rx_outside_is_info() {
        let found = check(&codeplug(vec![simplex("Odd", "30.5")]));
        assert_eq!(
            codes(&found),
            vec![Code::RxOutsideBands, Code::TxOutsideBands]
        );
        assert_eq!(found[0].severity, Severity::Info);
        assert_eq!(found[1].severity, Severity::Warning);
        assert_eq!(found[1].location.field.as_deref(), Some("tx_frequency"));
        assert_eq!(found[0].location.field.as_deref(), Some("rx_frequency"));
        assert!(found[1].message.contains("30.5 MHz"));
        assert!(found[1].help.is_some());
    }

    #[test]
    fn band_edges_are_inclusive() {
        let ok = check(&codeplug(vec![simplex("Top", "148.000")]));
        assert_eq!(ok, vec![]);
        let found = check(&codeplug(vec![simplex("Over", "148.001")]));
        assert_eq!(
            codes(&found),
            vec![Code::RxOutsideBands, Code::TxOutsideBands]
        );
    }

    #[test]
    fn rx_only_channels_skip_transmit_checks() {
        // Weather radio: not amateur, and its (unused) transmit frequency is meaningless.
        let mut wx = simplex("NOAA 1", "162.550");
        wx.rx_only = true;
        let mut off = channel("Broadcast", "100.1", "999.0");
        off.rx_only = true;
        assert_eq!(check(&codeplug(vec![wx, off])), vec![]);
    }

    #[test]
    fn rx_only_channel_outside_bands_still_gets_info() {
        let mut ch = simplex("Mystery", "30.0");
        ch.rx_only = true;
        let found = check(&codeplug(vec![ch]));
        assert_eq!(codes(&found), vec![Code::RxOutsideBands]);
    }

    #[test]
    fn crossband_is_info_and_skips_offset_check() {
        let found = check(&codeplug(vec![channel("Cross", "146.52", "446.0")]));
        let d = only(found);
        assert_eq!(d.code, Code::Crossband);
        assert_eq!(d.severity, Severity::Info);
        assert!(d.message.contains("Amateur 2m"));
        assert!(d.message.contains("Amateur 70cm"));
    }

    #[test]
    fn standard_offsets_are_accepted_both_directions() {
        let cp = codeplug(vec![
            channel("Two plus", "147.0", "147.6"),
            channel("Two minus", "146.94", "146.34"),
            channel("Six", "53.01", "52.01"),
            channel("Six half", "52.525", "52.025"),
            channel("Ten", "29.6", "29.5"),
            channel("Quarter", "223.9", "222.3"),
            channel("Seventy", "442.0", "447.0"),
            channel("Thirty-three", "927.0", "902.0"),
            channel("Thirty-three b", "927.5", "915.5"),
            channel("Twenty-three", "1291.0", "1271.0"),
        ]);
        assert_eq!(check(&cp), vec![]);
    }

    #[test]
    fn unusual_offset_warns_with_usual_offsets() {
        let found = check(&codeplug(vec![channel("Odd", "146.94", "145.94")]));
        let d = only(found);
        assert_eq!(d.code, Code::UnusualOffset);
        assert_eq!(d.severity, Severity::Warning);
        assert!(d.message.contains("1 MHz"), "{}", d.message);
        assert!(d.message.contains("600 kHz"), "{}", d.message);
        assert!(d.message.contains("Amateur 2m"));
        let found = check(&codeplug(vec![channel("Odd 6m", "52.0", "51.0")]));
        assert_eq!(found.len(), 0, "1 MHz is usual on 6m");
        let found = check(&codeplug(vec![channel("Odd 6m", "52.0", "51.2")]));
        assert!(only(found).message.contains("500 kHz or 1 MHz"));
    }

    #[test]
    fn bands_without_offsets_are_not_offset_checked() {
        // 13cm has no repeater offsets in the plan.
        let found = check(&codeplug(vec![channel("Wide", "2305.0", "2301.0")]));
        assert_eq!(found, vec![]);
    }

    #[test]
    fn murs_tx_warns_not_amateur() {
        let found = check(&codeplug(vec![simplex("MURS 1", "151.820")]));
        let d = only(found);
        assert_eq!(d.code, Code::TxNotAmateur);
        assert_eq!(d.severity, Severity::Warning);
        assert!(d.message.contains("MURS"), "{}", d.message);
        assert!(d.message.contains("type-accepted"), "{}", d.message);
        assert_eq!(d.location.field.as_deref(), Some("tx_frequency"));
    }

    #[test]
    fn frs_gmrs_tx_warns_with_license_text() {
        let found = check(&codeplug(vec![simplex("FRS 1", "462.5625")]));
        let d = only(found);
        assert_eq!(d.code, Code::TxNotAmateur);
        assert!(
            d.message.contains("GMRS requires a GMRS license"),
            "{}",
            d.message
        );
        assert!(
            d.message.contains(
                "FRS radios must be type-accepted; most amateur radios may not transmit on FRS"
            ),
            "{}",
            d.message
        );
    }

    #[test]
    fn gmrs_repeater_channel_has_usual_offset() {
        let found = check(&codeplug(vec![channel("GMRS 15R", "462.550", "467.550")]));
        // Only the license warning, no offset or crossband notice.
        assert_eq!(codes(&found), vec![Code::TxNotAmateur]);
        let found = check(&codeplug(vec![channel("GMRS odd", "462.550", "467.600")]));
        assert_eq!(codes(&found), vec![Code::TxNotAmateur, Code::UnusualOffset]);
    }

    #[test]
    fn other_services_tx_warns_but_rx_does_not() {
        let found = check(&codeplug(vec![simplex("Marine 16", "156.800")]));
        let d = only(found);
        assert_eq!(d.code, Code::TxNotAmateur);
        assert!(d.message.contains("Marine VHF"));
        let found = check(&codeplug(vec![simplex("Air", "121.5")]));
        assert_eq!(only(found).code, Code::TxNotAmateur);
    }

    #[test]
    fn crossband_from_unlisted_rx_gives_only_rx_info_and_tx_ok() {
        // Listen on broadcast FM (not amateur, in plan as Other), transmit on 2m.
        let found = check(&codeplug(vec![channel("Odd", "100.0", "146.52")]));
        assert_eq!(codes(&found), vec![Code::Crossband]);
        // Receive somewhere unlisted: info only for rx.
        let found = check(&codeplug(vec![channel("Odd", "30.0", "146.52")]));
        assert_eq!(codes(&found), vec![Code::RxOutsideBands]);
    }

    #[test]
    fn empty_bandplan_flags_everything_outside() {
        let plan = Bandplan {
            bands: vec![],
            ..Bandplan::default_us()
        };
        let diags = validate(&codeplug(vec![simplex("Calling", "146.52")]), &plan, None);
        let found: Vec<Code> = diags.iter().map(|d| d.code).collect();
        assert_eq!(
            found,
            vec![
                Code::BandplanInUse,
                Code::RxOutsideBands,
                Code::TxOutsideBands
            ]
        );
    }

    #[test]
    fn diagnostics_carry_item_and_field() {
        let found = check(&codeplug(vec![simplex("Odd", "30.5")]));
        for d in found {
            let item = d.location.item.unwrap();
            assert_eq!(item.kind, ItemKind::Channel);
            assert_eq!(item.id, "odd");
            assert_eq!(item.name, "Odd");
            assert!(d.location.field.is_some());
        }
    }

    // --- limits ---

    const TEST_RANGES: &[(Frequency, Frequency)] = &[
        (Frequency::from_mhz(136), Frequency::from_mhz(174)),
        (Frequency::from_mhz(400), Frequency::from_mhz(480)),
    ];

    fn limits() -> Limits {
        Limits {
            modes: &[ModeKind::Fm, ModeKind::Dmr],
            frequency_ranges: TEST_RANGES,
            channels: Some(2),
            channel_name_len: Some(8),
            zones: Some(1),
            zone_name_len: Some(4),
            channels_per_zone: Some(2),
            scan_lists: Some(1),
            scan_list_name_len: Some(4),
            channels_per_scan_list: Some(1),
            talkgroups: Some(1),
            talkgroup_name_len: Some(5),
            talkgroup_lists: Some(1),
            talkgroup_list_name_len: Some(3),
            talkgroups_per_list: Some(1),
            radio_ids: Some(1),
            radio_id_name_len: Some(4),
        }
    }

    fn check_limits_only(cp: &Codeplug, limits: &Limits) -> Vec<Diagnostic> {
        validate(cp, &Bandplan::default_us(), Some((limits, "TestRadio CPS")))
            .into_iter()
            .filter(|d| d.code.id().starts_with("V03"))
            .collect()
    }

    #[test]
    fn default_limits_check_nothing() {
        let mut ch = channel("A very long channel name", "146.52", "146.52");
        ch.mode = Mode::Am(AmSettings::default());
        let cp = codeplug(vec![ch]);
        assert_eq!(check_limits_only(&cp, &Limits::default()), vec![]);
    }

    #[test]
    fn unsupported_mode() {
        let mut am = simplex("Air", "146.52");
        am.mode = Mode::Am(AmSettings::default());
        let found = check_limits_only(&codeplug(vec![am]), &limits());
        let d = only(found);
        assert_eq!(d.code, Code::ModeUnsupported);
        assert_eq!(d.severity, Severity::Error);
        assert!(d.message.contains("AM"));
        assert!(d.message.contains("FM, DMR"));
        assert!(d.message.contains("TestRadio CPS"));
        assert_eq!(d.location.field.as_deref(), Some("mode"));
    }

    #[test]
    fn frequency_outside_target_range() {
        let found = check_limits_only(&codeplug(vec![channel("Wide", "146.0", "50.5")]), &limits());
        let d = only(found);
        assert_eq!(d.code, Code::FrequencyUnsupported);
        assert_eq!(d.location.field.as_deref(), Some("tx_frequency"));
        assert!(d.message.contains("50.5 MHz"));
        assert!(d.message.contains("136 MHz to 174 MHz"));

        // RX out of range, TX fine: reported for rx.
        let found = check_limits_only(&codeplug(vec![channel("Wide", "30.0", "146.0")]), &limits());
        assert_eq!(only(found).location.field.as_deref(), Some("rx_frequency"));

        // Both out of range: two diagnostics.
        let found = check_limits_only(&codeplug(vec![simplex("Wide", "30.0")]), &limits());
        assert_eq!(codes(&found), vec![Code::FrequencyUnsupported; 2]);
    }

    #[test]
    fn rx_only_channels_only_need_rx_in_range() {
        let mut ch = channel("Listen", "162.55", "30.0");
        ch.rx_only = true;
        assert_eq!(check_limits_only(&codeplug(vec![ch]), &limits()), vec![]);
        let mut ch = channel("Listen", "30.0", "162.55");
        ch.rx_only = true;
        let found = check_limits_only(&codeplug(vec![ch]), &limits());
        assert_eq!(only(found).location.field.as_deref(), Some("rx_frequency"));
    }

    #[test]
    fn range_edges_are_inclusive() {
        let found = check_limits_only(
            &codeplug(vec![simplex("Edge", "136.0"), simplex("Edge2", "480.0")]),
            &limits(),
        );
        assert_eq!(found, vec![]);
        let found = check_limits_only(&codeplug(vec![simplex("Edge", "135.999999")]), &limits());
        assert_eq!(found.len(), 2);
    }

    #[test]
    fn count_over_max_is_reported_once_per_kind() {
        let cp = codeplug(vec![
            simplex("One", "146.52"),
            simplex("Two", "146.55"),
            simplex("Three", "146.58"),
            simplex("Four", "146.61"),
            simplex("Five", "146.64"),
        ]);
        let found = check_limits_only(&cp, &limits());
        let d = only(found);
        assert_eq!(d.code, Code::CountExceeded);
        assert!(d.message.contains("5 channels"), "{}", d.message);
        assert!(d.message.contains("at most 2"), "{}", d.message);
        assert!(d.message.contains("3 will not fit"), "{}", d.message);
        assert!(d.message.contains("left out"));
        assert!(d.message.contains("TestRadio CPS"));
    }

    #[test]
    fn counts_of_every_kind() {
        let mut cp = codeplug(vec![simplex("One", "146.52")]);
        cp.zones = vec![zone("A", &["one"]), zone("B", &["one"])];
        cp.scan_lists = (0..2)
            .map(|i| ScanList {
                id: Id::new(format!("s{i}")),
                name: format!("S{i}"),
                channels: vec![Id::new("one")],
                provenance: None,
                extras: Extras::new(),
            })
            .collect();
        cp.talkgroups = vec![talkgroup("A", 1), talkgroup("B", 2)];
        cp.talkgroup_lists = (0..2)
            .map(|i| TalkgroupList {
                id: Id::new(format!("t{i}")),
                name: format!("T{i}"),
                talkgroups: vec![Id::new("a")],
                provenance: None,
                extras: Extras::new(),
            })
            .collect();
        cp.radio_ids = (0..2)
            .map(|i| RadioId {
                id: Id::new(format!("r{i}")),
                name: format!("R{i}"),
                number: DmrNumber::new(1000 + i).unwrap(),
                provenance: None,
                extras: Extras::new(),
            })
            .collect();
        let found = check_limits_only(&cp, &limits());
        assert_eq!(codes(&found), vec![Code::CountExceeded; 5]);
        let fields: Vec<&str> = found
            .iter()
            .map(|d| d.location.field.as_deref().unwrap())
            .collect();
        assert_eq!(
            fields,
            vec![
                "zones",
                "scan_lists",
                "talkgroups",
                "talkgroup_lists",
                "radio_ids"
            ]
        );
        assert!(found[1].message.contains("2 scan lists"));
        assert!(found[4].message.contains("1 will not fit"));
    }

    #[test]
    fn long_names_are_warnings_with_shortened_name() {
        let found = check_limits_only(
            &codeplug(vec![simplex("Local Repeater", "146.52")]),
            &limits(),
        );
        let d = only(found);
        assert_eq!(d.code, Code::NameTooLong);
        assert_eq!(d.severity, Severity::Warning);
        assert!(d.message.contains("14 characters"), "{}", d.message);
        assert!(
            d.message.contains("TestRadio CPS allows 8"),
            "{}",
            d.message
        );
        let change = d.change.unwrap();
        assert_eq!(change.before, "Local Repeater");
        assert_eq!(change.after, "Local Re");
        assert_eq!(d.location.field.as_deref(), Some("name"));
    }

    #[test]
    fn name_length_counts_characters_and_trims_shortened_name() {
        // Exactly 8 characters (some multi-byte) is fine.
        let found = check_limits_only(&codeplug(vec![simplex("Café ñññ", "146.52")]), &limits());
        assert_eq!(found, vec![]);
        // Cut after a space: the shortened name has no trailing space.
        let found = check_limits_only(&codeplug(vec![simplex("Simplex 146", "146.52")]), &limits());
        assert_eq!(found[0].change.as_ref().unwrap().after, "Simplex");
    }

    #[test]
    fn name_limits_apply_to_every_kind() {
        let mut cp = codeplug(vec![simplex("One", "146.52")]);
        cp.zones.push(zone("Zone A", &["one"]));
        cp.scan_lists.push(ScanList {
            id: Id::new("s"),
            name: "Scan A".into(),
            channels: vec![Id::new("one")],
            provenance: None,
            extras: Extras::new(),
        });
        cp.talkgroups.push(talkgroup("Group A", 1));
        cp.talkgroup_lists.push(TalkgroupList {
            id: Id::new("t"),
            name: "List".into(),
            talkgroups: vec![Id::new("group-a")],
            provenance: None,
            extras: Extras::new(),
        });
        cp.radio_ids.push(RadioId {
            id: Id::new("r"),
            name: "My ID".into(),
            number: DmrNumber::new(1).unwrap(),
            provenance: None,
            extras: Extras::new(),
        });
        let found = check_limits_only(&cp, &limits());
        let kinds: Vec<ItemKind> = found
            .iter()
            .map(|d| d.location.item.as_ref().unwrap().kind)
            .collect();
        assert_eq!(
            kinds,
            vec![
                ItemKind::Zone,
                ItemKind::ScanList,
                ItemKind::Talkgroup,
                ItemKind::TalkgroupList,
                ItemKind::RadioId
            ]
        );
        assert!(found.iter().all(|d| d.code == Code::NameTooLong));
    }

    #[test]
    fn list_members_over_max() {
        let mut cp = codeplug(vec![simplex("One", "146.52"), simplex("Two", "146.55")]);
        cp.zones.push(zone("Big", &["one", "two", "one"]));
        cp.scan_lists.push(ScanList {
            id: Id::new("s"),
            name: "Scan".into(),
            channels: vec![Id::new("one"), Id::new("two")],
            provenance: None,
            extras: Extras::new(),
        });
        cp.talkgroups.push(talkgroup("A", 1));
        cp.talkgroup_lists.push(TalkgroupList {
            id: Id::new("t"),
            name: "TGL".into(),
            talkgroups: vec![Id::new("a"), Id::new("a")],
            provenance: None,
            extras: Extras::new(),
        });
        let found = check_limits_only(&cp, &limits());
        assert_eq!(codes(&found), vec![Code::ListTooLong; 3]);
        assert!(
            found[0].message.contains("3 channels"),
            "{}",
            found[0].message
        );
        assert!(
            found[0].message.contains("allows 2 per zone"),
            "{}",
            found[0].message
        );
        assert!(found[0].message.contains("last 1 will be left out"));
        assert_eq!(found[0].location.field.as_deref(), Some("channels"));
        assert_eq!(
            found[2].location.item.as_ref().unwrap().kind,
            ItemKind::TalkgroupList
        );
    }

    #[test]
    fn limits_are_only_checked_when_given() {
        let cp = codeplug(vec![simplex("A name that is long", "30.0")]);
        let without = validate(&cp, &Bandplan::default_us(), None);
        assert!(without.iter().all(|d| !d.code.id().starts_with("V03")));
        let with = validate(&cp, &Bandplan::default_us(), Some((&limits(), "X")));
        assert!(with.iter().any(|d| d.code.id().starts_with("V03")));
    }
}
