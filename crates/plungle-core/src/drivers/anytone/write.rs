//! Writing the shared model as an Anytone CPS import package.

use std::collections::{BTreeSet, HashMap, HashSet};

use super::read::{ALERT_ON, CH_TX_PROHIBIT, ZONE_A_KEY, ZONE_B_KEY};
use super::vocab::{self, ChannelType};
use super::{
    ColumnKind, Dialect, ENCODING, FREQUENCY_RANGES, LIST_FILE_KEY, MAX_CHANNEL_NUMBER,
    MAX_CHANNELS, MAX_CHANNELS_PER_SCAN_LIST, MAX_CHANNELS_PER_ZONE, MAX_NAME, MAX_RADIO_IDS,
    MAX_RX_GROUPS, MAX_SCAN_LISTS, MAX_TALKGROUPS, MAX_TALKGROUPS_PER_RX_GROUP, MAX_ZONES,
    TALKGROUPS_FILE_KEY, VFO_ROWS_KEY, extra, header_key, quote_all, render_text,
};
use crate::diagnostics::{Code, Diagnostic, Diagnostics, ItemKind};
use crate::drivers::csv_util;
use crate::model::{
    Channel, Codeplug, Extras, FmSettings, Id, Mode, NameIndex, Talkgroup, TxPermit,
};
use crate::package::FileSet;
use crate::text;
use crate::values::{Frequency, Power, Squelch, Timeout, Tone};

/// How many names an aggregated message lists before saying "and N more".
const MAX_LISTED: usize = 8;

const CH_NUMBER_KEY: &str = "No.";

/// Columns whose cells plungle computes, per file. A kept header lacking one gets it added.
const MODELED_RADIO_ID: &[&str] = &["No.", "Radio ID", "Name"];
const MODELED_TALKGROUP: &[&str] = &["No.", "Radio ID", "Name", "Call Type", "Call Alert"];
const MODELED_RX_GROUP: &[&str] = &["No.", "Group Name", "Contact", "Contact TG/DMR ID"];
const MODELED_SCAN_LIST: &[&str] = &[
    "No.",
    "Scan List Name",
    "Scan Channel Member",
    "Scan Channel Member RX Frequency",
    "Scan Channel Member TX Frequency",
];
const MODELED_ZONE: &[&str] = &[
    "No.",
    "Zone Name",
    "Zone Channel Member",
    "Zone Channel Member RX Frequency",
    "Zone Channel Member TX Frequency",
    "A Channel",
    "A Channel RX Frequency",
    "A Channel TX Frequency",
    "B Channel",
    "B Channel RX Frequency",
    "B Channel TX Frequency",
];
const MODELED_CHANNEL: &[&str] = &[
    "No.",
    "Channel Name",
    "Receive Frequency",
    "Transmit Frequency",
    "Channel Type",
    "Transmit Power",
    "Band Width",
    "CTCSS/DCS Decode",
    "CTCSS/DCS Encode",
    "Contact",
    "Contact Call Type",
    "Contact TG/DMR ID",
    "Radio ID",
    "Busy Lock/TX Permit",
    "Squelch Mode",
    "Color Code",
    "Slot",
    "Scan List",
    "Receive Group List",
    "PTT Prohibit",
];

pub(super) fn generate_package(
    d: &Dialect,
    codeplug: &Codeplug,
    diags: &mut Diagnostics,
) -> FileSet {
    let model_names = codeplug.names();

    // 1. Decide which items are written, and under which names. Names are the references between
    //    the files, so they are fitted (length, encoding, uniqueness) before anything is written.
    let talkgroups = plan_talkgroups(codeplug, diags);
    let radio_ids = plan_radio_ids(codeplug, diags);
    let channels = plan_channels(d, codeplug, diags);

    let talkgroup_members: HashMap<Id, Member> = talkgroups
        .iter()
        .map(|p| {
            (
                p.talkgroup.id.clone(),
                Member {
                    name: p.name.clone(),
                    first: p.talkgroup.number.value().to_string(),
                    second: String::new(),
                },
            )
        })
        .collect();
    let channel_members: HashMap<Id, Member> = channels
        .iter()
        .map(|p| {
            (
                p.channel.id.clone(),
                Member {
                    name: p.name.clone(),
                    first: p.rx.format_mhz(5),
                    second: p.tx.format_mhz(5),
                },
            )
        })
        .collect();

    let rx_groups = plan_groups(
        ItemKind::TalkgroupList,
        codeplug
            .talkgroup_lists
            .iter()
            .map(|l| GroupSpec {
                id: &l.id,
                name: &l.name,
                members: &l.talkgroups,
                extras: &l.extras,
            })
            .collect(),
        &GroupRules {
            max_groups: MAX_RX_GROUPS,
            unique_names: true,
            max_members: MAX_TALKGROUPS_PER_RX_GROUP,
            member_kind: ItemKind::Talkgroup,
        },
        &talkgroup_members,
        &model_names,
        diags,
    );
    let scan_lists = plan_groups(
        ItemKind::ScanList,
        codeplug
            .scan_lists
            .iter()
            .map(|l| GroupSpec {
                id: &l.id,
                name: &l.name,
                members: &l.channels,
                extras: &l.extras,
            })
            .collect(),
        &GroupRules {
            max_groups: MAX_SCAN_LISTS,
            unique_names: true,
            max_members: MAX_CHANNELS_PER_SCAN_LIST,
            member_kind: ItemKind::Channel,
        },
        &channel_members,
        &model_names,
        diags,
    );
    let zones = plan_groups(
        ItemKind::Zone,
        codeplug
            .zones
            .iter()
            .map(|z| GroupSpec {
                id: &z.id,
                name: &z.name,
                members: &z.channels,
                extras: &z.extras,
            })
            .collect(),
        &GroupRules {
            max_groups: MAX_ZONES,
            // Nothing refers to a zone by name, so a duplicate zone name is left alone.
            unique_names: false,
            max_members: MAX_CHANNELS_PER_ZONE,
            member_kind: ItemKind::Channel,
        },
        &channel_members,
        &model_names,
        diags,
    );
    report_not_written(codeplug, &channels, &radio_ids, diags);

    // 2. Render the files.
    let radio_names: HashMap<Id, String> = radio_ids
        .iter()
        .map(|p| (p.radio_id.id.clone(), p.name.clone()))
        .collect();
    let list_names: HashMap<Id, String> = rx_groups
        .iter()
        .map(|g| (g.id.clone(), g.name.clone()))
        .collect();
    let scan_names: HashMap<Id, String> = scan_lists
        .iter()
        .map(|g| (g.id.clone(), g.name.clone()))
        .collect();
    let first_contact = talkgroups.first().map(|p| {
        (
            p.name.clone(),
            vocab::call_type_text(p.talkgroup.call_type).to_string(),
            p.talkgroup.number.value().to_string(),
        )
    });
    let output = Output {
        d,
        codeplug,
        talkgroups: &talkgroups,
        talkgroup_names: talkgroups
            .iter()
            .map(|p| (p.talkgroup.id.clone(), p))
            .collect(),
        radio_names: &radio_names,
        list_names: &list_names,
        scan_names: &scan_names,
        channel_members: &channel_members,
        model: &model_names,
        first_contact,
        first_radio: radio_ids.first().map(|p| p.name.clone()),
        rx_group_members: &rx_groups,
    };

    let mut outputs: Vec<(String, String)> = vec![
        (
            d.channel_file.to_string(),
            output.channel_file(&channels, diags),
        ),
        (
            d.radio_ids_file.to_string(),
            output.radio_id_file(&radio_ids, diags),
        ),
        (d.zone_file.to_string(), output.zone_file(&zones, diags)),
        (
            d.scan_list_file.to_string(),
            output.scan_list_file(&scan_lists, diags),
        ),
        (
            output.talkgroups_file_name().to_string(),
            output.talkgroup_file(diags),
        ),
        (
            d.rx_group_file.to_string(),
            output.rx_group_file(&rx_groups, diags),
        ),
    ];
    // Files plungle keeps verbatim (APRS, HotKey, ...).
    if let Some(own) = codeplug.extras.get(d.driver_id) {
        for (key, value) in own {
            let taken = outputs.iter().any(|(n, _)| n.eq_ignore_ascii_case(key));
            if key.to_ascii_lowercase().ends_with(".csv") && !taken {
                outputs.push((key.clone(), value.clone()));
            }
        }
    }
    let mut files = FileSet::new();
    let mut written: Vec<String> = Vec::new();
    for (name, text) in outputs {
        files.put(&name, render_text(&name, &text, diags));
        written.push(name);
    }

    // The index file lists what was written, in the CPS's order.
    let mut names = written.clone();
    names.sort_by_key(|n| {
        d.file_order
            .iter()
            .position(|o| o.eq_ignore_ascii_case(n))
            .unwrap_or(usize::MAX)
    });
    let mut list = format!("{}\n", names.len());
    for (i, name) in names.iter().enumerate() {
        list.push_str(&format!("{i},\"{name}\"\n"));
    }
    let list_name = extra(&codeplug.extras, LIST_FILE_KEY)
        .map_or_else(|| d.default_list_name.to_string(), str::to_string);
    files.put(&list_name, render_text(&list_name, &list, diags));
    files
}

// --- planning: what is written, and under which names ----------------------------------------------

/// A name plus two strings that go with it in a list file (frequencies of a channel, or the DMR ID
/// of a talkgroup), which is how the CPS identifies list members.
#[derive(Clone)]
struct Member {
    name: String,
    first: String,
    second: String,
}

struct PlannedTalkgroup<'a> {
    talkgroup: &'a Talkgroup,
    name: String,
}

struct PlannedRadioId<'a> {
    radio_id: &'a crate::model::RadioId,
    name: String,
}

struct PlannedChannel<'a> {
    channel: &'a Channel,
    name: String,
    rx: Frequency,
    tx: Frequency,
}

/// "A", "B", "C" and 12 more, for messages that name many items.
fn list_some(names: &[String]) -> String {
    let shown: Vec<String> = names
        .iter()
        .take(MAX_LISTED)
        .map(|n| format!("\"{n}\""))
        .collect();
    let more = names.len().saturating_sub(MAX_LISTED);
    if more > 0 {
        format!("{} and {more} more", shown.join(", "))
    } else {
        shown.join(", ")
    }
}

/// Splits a list at `max` items: the part that fits, and the rest.
fn split_at_limit<T>(items: &[T], max: usize) -> (&[T], &[T]) {
    items.split_at_checked(max).unwrap_or((items, &[]))
}

fn report_over_limit(kind: ItemKind, dropped: Vec<String>, max: usize, diags: &mut Diagnostics) {
    if dropped.is_empty() {
        return;
    }
    let noun = kind.noun();
    diags.push(
        Diagnostic::new(
            Code::ItemDropped,
            format!(
                "The Anytone radio holds at most {max} {noun}s; the last {} were left out: {}",
                dropped.len(),
                list_some(&dropped)
            ),
        )
        .help(format!(
            "Remove {noun}s you do not need, or split the codeplug into several. The first {max} (in list order) were written."
        )),
    );
}

fn name_diag(
    code: Code,
    kind: ItemKind,
    id: &Id,
    original: &str,
    message: String,
    after: &str,
) -> Diagnostic {
    Diagnostic::new(code, message)
        .item(kind, id.as_str(), original)
        .field("name")
        .change(original, after)
}

fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// `name` with " 2", " 3", ... appended (the name is cut to make room) until `taken` says no.
fn make_unique(name: &str, taken: impl Fn(&str) -> bool) -> String {
    for n in 2u32.. {
        let suffix = format!(" {n}");
        let room = MAX_NAME.saturating_sub(suffix.chars().count());
        let candidate: String = name.chars().take(room).chain(suffix.chars()).collect();
        if !taken(&candidate) {
            return candidate;
        }
    }
    name.to_string()
}

/// Makes a name fit the CPS: control characters replaced, an empty name filled in, characters the
/// encoding cannot hold replaced, cut to 16 characters. Each change is reported.
fn fit_name(
    kind: ItemKind,
    id: &Id,
    original: &str,
    position: usize,
    diags: &mut Diagnostics,
) -> String {
    let noun = kind.noun();
    let mut name: String = original
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if name != original {
        diags.push(name_diag(
            Code::NameRenamed,
            kind,
            id,
            original,
            format!("The {noun} name contains line breaks or control characters, which a CSV file cannot hold; they were replaced with spaces"),
            &name,
        ));
    }
    // The CPS separates the members of zone, scan list and receive group lists with "|".
    if name.contains('|') {
        let replaced = name.replace('|', "/");
        diags.push(
            name_diag(
                Code::NameRenamed,
                kind,
                id,
                original,
                format!("The {noun} name contains \"|\", which the CPS uses to separate the members of its lists; it was replaced with \"/\""),
                &replaced,
            )
            .help("Rename it to choose the wording yourself."),
        );
        name = replaced;
    }
    if name.trim().is_empty() {
        let fallback = format!("{} {}", capitalize(noun), position + 1);
        diags.push(name_diag(
            Code::NameRenamed,
            kind,
            id,
            original,
            format!("A {noun} has no name; it is called \"{fallback}\" in the output"),
            &fallback,
        ));
        name = fallback;
    }
    if let Some(fitted) = text::fit_to_encoding(&name, ENCODING) {
        diags.push(
            name_diag(
                Code::EncodeReplaced,
                kind,
                id,
                original,
                format!("The {noun} name has characters the Anytone CSV cannot store ({ENCODING}); they were replaced"),
                &fitted,
            )
            .help("Use plain letters and digits if you want the name kept exactly."),
        );
        name = fitted;
    }
    if name.chars().count() > MAX_NAME {
        let short: String = name.chars().take(MAX_NAME).collect();
        diags.push(
            name_diag(
                Code::NameTruncated,
                kind,
                id,
                original,
                format!("The {noun} name is longer than the {MAX_NAME} characters the Anytone CPS allows; it was shortened"),
                &short,
            )
            .help(format!("Give the {noun} a shorter name to choose the wording yourself.")),
        );
        name = short;
    }
    name
}

/// Fits all names of one kind; if `unique`, also makes them unique ignoring case (the CPS refers
/// to these items by name alone). A name that is `None` (any case) is renamed too, because "None"
/// in a channel's cell means "no reference".
fn fit_names(
    kind: ItemKind,
    items: &[(&Id, &str)],
    unique: bool,
    diags: &mut Diagnostics,
) -> Vec<String> {
    let noun = kind.noun();
    let mut used: HashSet<String> = HashSet::new();
    let mut result = Vec::with_capacity(items.len());
    for (position, (id, original)) in items.iter().enumerate() {
        let mut name = fit_name(kind, id, original, position, diags);
        // A contact called "None" would be read back as "no contact" in a channel's cell.
        let reserved =
            (unique || kind == ItemKind::Talkgroup) && name.trim().eq_ignore_ascii_case("none");
        if reserved || (unique && used.contains(&name.to_lowercase())) {
            let renamed = make_unique(&name, |c| {
                used.contains(&c.to_lowercase()) || c.trim().eq_ignore_ascii_case("none")
            });
            let message = if reserved {
                format!(
                    "In the Anytone CSV \"None\" means \"no {noun}\", so a {noun} cannot have that name; it was renamed"
                )
            } else {
                format!(
                    "Another {noun} already has the name \"{name}\" (capitals are ignored); a number was added so that references stay unambiguous"
                )
            };
            diags.push(
                name_diag(Code::NameRenamed, kind, id, original, message, &renamed)
                    .help("Rename it to choose the wording yourself."),
            );
            name = renamed;
        }
        if unique {
            used.insert(name.to_lowercase());
        }
        result.push(name);
    }
    result
}

fn plan_talkgroups<'a>(
    codeplug: &'a Codeplug,
    diags: &mut Diagnostics,
) -> Vec<PlannedTalkgroup<'a>> {
    let (kept, dropped) = split_at_limit(&codeplug.talkgroups, MAX_TALKGROUPS);
    report_over_limit(
        ItemKind::Talkgroup,
        dropped.iter().map(|t| t.name.clone()).collect(),
        MAX_TALKGROUPS,
        diags,
    );
    // Contacts are found by name together with their DMR ID, so names need not be unique.
    let inputs: Vec<(&Id, &str)> = kept.iter().map(|t| (&t.id, t.name.as_str())).collect();
    let names = fit_names(ItemKind::Talkgroup, &inputs, false, diags);
    kept.iter()
        .zip(names)
        .map(|(talkgroup, name)| PlannedTalkgroup { talkgroup, name })
        .collect()
}

fn plan_radio_ids<'a>(codeplug: &'a Codeplug, diags: &mut Diagnostics) -> Vec<PlannedRadioId<'a>> {
    let (kept, dropped) = split_at_limit(&codeplug.radio_ids, MAX_RADIO_IDS);
    report_over_limit(
        ItemKind::RadioId,
        dropped.iter().map(|r| r.name.clone()).collect(),
        MAX_RADIO_IDS,
        diags,
    );
    let inputs: Vec<(&Id, &str)> = kept.iter().map(|r| (&r.id, r.name.as_str())).collect();
    let names = fit_names(ItemKind::RadioId, &inputs, true, diags);
    kept.iter()
        .zip(names)
        .map(|(radio_id, name)| PlannedRadioId { radio_id, name })
        .collect()
}

fn in_frequency_range(frequency: Frequency) -> bool {
    FREQUENCY_RANGES
        .iter()
        .any(|(low, high)| frequency >= *low && frequency <= *high)
}

fn frequency_ranges_text() -> String {
    let ranges: Vec<String> = FREQUENCY_RANGES
        .iter()
        .map(|(low, high)| format!("{}-{}", low.format_mhz(0), high))
        .collect();
    ranges.join(" and ")
}

/// What is wrong with a channel's frequencies, if anything. A receive-only channel's TX frequency
/// is not used, so only its RX frequency has to be valid.
fn frequency_problem(channel: &Channel) -> Option<String> {
    if !in_frequency_range(channel.rx_frequency) {
        return Some(format!("its receive frequency is {}", channel.rx_frequency));
    }
    if !channel.rx_only && !in_frequency_range(channel.tx_frequency) {
        return Some(format!(
            "its transmit frequency is {}",
            channel.tx_frequency
        ));
    }
    None
}

/// A "value changed" warning for a channel, located at the channel and the CPS column.
fn changed(
    file: &str,
    channel: &Channel,
    column: &str,
    field: &str,
    message: String,
    change: (&str, &str),
) -> Diagnostic {
    Diagnostic::new(Code::ValueChanged, message)
        .file(file)
        .column(column)
        .item(ItemKind::Channel, channel.id.as_str(), &channel.name)
        .field(field)
        .change(change.0, change.1)
}

/// Rounds to the 10 Hz the CSV can hold, reporting a change.
fn csv_frequency(
    d: &Dialect,
    channel: &Channel,
    column: &str,
    field: &str,
    frequency: Frequency,
    diags: &mut Diagnostics,
) -> Frequency {
    if frequency.fits_mhz_decimals(5) {
        return frequency;
    }
    let used = Frequency::from_hz(frequency.hz().saturating_add(5) / 10 * 10);
    diags.push(changed(
        d.channel_file,
        channel,
        column,
        field,
        format!(
            "{frequency} has more precision than the Anytone CSV (10 Hz steps); it was rounded"
        ),
        (&frequency.to_string(), &used.to_string()),
    ));
    used
}

fn plan_channels<'a>(
    d: &Dialect,
    codeplug: &'a Codeplug,
    diags: &mut Diagnostics,
) -> Vec<PlannedChannel<'a>> {
    let mut writable: Vec<&Channel> = Vec::new();
    for channel in &codeplug.channels {
        if matches!(channel.mode, Mode::Am(_)) {
            diags.push(
                Diagnostic::new(
                    Code::ItemDropped,
                    format!(
                        "Channel \"{}\" is an AM channel; the Anytone CSV only has FM and DMR channels, so it was left out",
                        channel.name
                    ),
                )
                .file(d.channel_file)
                .item(ItemKind::Channel, channel.id.as_str(), &channel.name)
                .help("Keep AM channels in a codeplug for a radio that supports AM."),
            );
        } else if let Some(problem) = frequency_problem(channel) {
            diags.push(
                Diagnostic::new(
                    Code::ItemDropped,
                    format!(
                        "Channel \"{}\" was left out: {problem}, which is outside the {} that the Anytone radios can use",
                        channel.name,
                        frequency_ranges_text()
                    ),
                )
                .file(d.channel_file)
                .item(ItemKind::Channel, channel.id.as_str(), &channel.name)
                .help("Check the frequency in the source codeplug."),
            );
        } else {
            writable.push(channel);
        }
    }
    let (kept, dropped) = split_at_limit(&writable, MAX_CHANNELS);
    report_over_limit(
        ItemKind::Channel,
        dropped.iter().map(|c| c.name.clone()).collect(),
        MAX_CHANNELS,
        diags,
    );
    let inputs: Vec<(&Id, &str)> = kept.iter().map(|c| (&c.id, c.name.as_str())).collect();
    let names = fit_names(ItemKind::Channel, &inputs, false, diags);

    // Zones and scan lists name a channel together with its frequencies, so two channels may
    // share a name unless their frequencies are the same too.
    let mut planned = Vec::with_capacity(kept.len());
    let mut used: HashSet<(String, u64, u64)> = HashSet::new();
    for (channel, mut name) in kept.iter().copied().zip(names) {
        let rx = csv_frequency(
            d,
            channel,
            "Receive Frequency",
            "rx_frequency",
            channel.rx_frequency,
            diags,
        );
        // A receive-only channel's TX frequency is never used; if it is not a valid one (other
        // CPSs may leave it at 0), the RX frequency is written there instead.
        let tx = if channel.rx_only && !in_frequency_range(channel.tx_frequency) {
            diags.push(changed(
                d.channel_file,
                channel,
                "Transmit Frequency",
                "tx_frequency",
                "This receive-only channel has no usable transmit frequency; the receive frequency is written instead".to_string(),
                (&channel.tx_frequency.to_string(), &channel.rx_frequency.to_string()),
            ));
            rx
        } else {
            csv_frequency(
                d,
                channel,
                "Transmit Frequency",
                "tx_frequency",
                channel.tx_frequency,
                diags,
            )
        };
        let key = |n: &str| (n.to_lowercase(), rx.hz(), tx.hz());
        if used.contains(&key(&name)) {
            let renamed = make_unique(&name, |c| used.contains(&key(c)));
            diags.push(
                name_diag(
                    Code::NameRenamed,
                    ItemKind::Channel,
                    &channel.id,
                    &channel.name,
                    format!("Another channel already has the name \"{name}\" and the same frequencies; a number was added so that zones and scan lists stay unambiguous"),
                    &renamed,
                )
                .help("Rename it to choose the wording yourself."),
            );
            name = renamed;
        }
        used.insert(key(&name));
        planned.push(PlannedChannel {
            channel,
            name,
            rx,
            tx,
        });
    }
    planned
}

/// What a zone, scan list or receive group list is made of, as far as writing it is concerned.
struct GroupSpec<'a> {
    id: &'a Id,
    name: &'a str,
    members: &'a [Id],
    extras: &'a Extras,
}

struct GroupRules {
    max_groups: usize,
    unique_names: bool,
    max_members: usize,
    member_kind: ItemKind,
}

/// A list ready to be written: final name and its members.
struct Group<'a> {
    id: &'a Id,
    name: String,
    members: Vec<Member>,
    extras: &'a Extras,
}

/// Keeps the first `max_groups`, fits names, and replaces member ids by the members' output
/// names, leaving out (and reporting) members that were not written or that exceed the list size.
fn plan_groups<'a>(
    kind: ItemKind,
    specs: Vec<GroupSpec<'a>>,
    rules: &GroupRules,
    member_names: &HashMap<Id, Member>,
    model_names: &NameIndex,
    diags: &mut Diagnostics,
) -> Vec<Group<'a>> {
    let (kept, dropped) = split_at_limit(&specs, rules.max_groups);
    report_over_limit(
        kind,
        dropped.iter().map(|g| g.name.to_string()).collect(),
        rules.max_groups,
        diags,
    );
    let inputs: Vec<(&Id, &str)> = kept.iter().map(|g| (g.id, g.name)).collect();
    let fitted = fit_names(kind, &inputs, rules.unique_names, diags);

    let member_noun = rules.member_kind.noun();
    let display = |id: &Id| {
        model_names
            .name(rules.member_kind, id)
            .unwrap_or(id.as_str())
            .to_string()
    };
    let mut groups = Vec::new();
    for (spec, name) in kept.iter().zip(fitted) {
        let mut members: Vec<Member> = Vec::new();
        let mut missing: Vec<String> = Vec::new();
        let mut overflow: Vec<String> = Vec::new();
        for member in spec.members {
            match member_names.get(member) {
                None => missing.push(display(member)),
                Some(_) if members.len() >= rules.max_members => overflow.push(display(member)),
                Some(found) => members.push(found.clone()),
            }
        }
        if !missing.is_empty() {
            diags.push(
                Diagnostic::new(
                    Code::ReferenceDropped,
                    format!(
                        "{} {member_noun}(s) were removed from the {} \"{}\" because they are not in the output: {}",
                        missing.len(),
                        kind.noun(),
                        spec.name,
                        list_some(&missing)
                    ),
                )
                .item(kind, spec.id.as_str(), spec.name)
                .help("They were left out of the output (see the other messages) or do not exist."),
            );
        }
        if !overflow.is_empty() {
            diags.push(
                Diagnostic::new(
                    Code::ReferenceDropped,
                    format!(
                        "The {} \"{}\" can hold {} {member_noun}s; the last {} were removed from it: {}",
                        kind.noun(),
                        spec.name,
                        rules.max_members,
                        overflow.len(),
                        list_some(&overflow)
                    ),
                )
                .item(kind, spec.id.as_str(), spec.name)
                .help(format!(
                    "Split the {} into several, or remove {member_noun}s from it.",
                    kind.noun()
                )),
            );
        }
        groups.push(Group {
            id: spec.id,
            name,
            members,
            extras: spec.extras,
        });
    }
    groups
}

/// One aggregated information message about `count` items.
fn note_not_written(count: usize, message: String, help: &str, diags: &mut Diagnostics) {
    if count > 0 {
        diags.push(Diagnostic::new(Code::DataNotWritten, message).help(help.to_string()));
    }
}

/// Data the Anytone CSV files have no place for, reported once each (information, not a warning,
/// since nothing that affects what the radio transmits on is lost).
fn report_not_written(
    codeplug: &Codeplug,
    channels: &[PlannedChannel],
    radio_ids: &[PlannedRadioId],
    diags: &mut Diagnostics,
) {
    let timeouts = channels
        .iter()
        .filter(|p| matches!(p.channel.tx_timeout, Timeout::Seconds(_)))
        .count();
    note_not_written(
        timeouts,
        format!(
            "The Anytone CSV has no per-channel transmit timeout (the radio has one global timer); it was not written for {timeouts} channel(s)"
        ),
        "Set the TOT in the Anytone CPS (Optional Setting) after importing.",
        diags,
    );
    let squelches = channels
        .iter()
        .filter(|p| matches!(&p.channel.mode, Mode::Fm(fm) if matches!(fm.squelch, Squelch::Percent(_))))
        .count();
    note_not_written(
        squelches,
        format!(
            "The Anytone CSV has no per-channel squelch level (the radio has one global setting); it was not written for {squelches} channel(s)"
        ),
        "Set the squelch level on the radio or in the CPS (Optional Setting).",
        diags,
    );
    let skips = channels
        .iter()
        .filter(|p| p.channel.scan.skip_zone || p.channel.scan.skip_all)
        .count();
    note_not_written(
        skips,
        format!(
            "The Anytone CSV has no scan skip flags; they were not written for {skips} channel(s)"
        ),
        "Build scan lists with only the channels you want scanned.",
        diags,
    );
    let _ = codeplug;
    let digital = channels
        .iter()
        .filter(|p| matches!(p.channel.mode, Mode::Dmr(_)))
        .count();
    if digital > 0 && radio_ids.is_empty() {
        diags.push(
            Diagnostic::new(
                Code::DefaultApplied,
                format!("The codeplug has no radio ID, so the Radio ID cell of {digital} digital channel(s) is empty and RadioIDList.CSV has no rows"),
            )
            .help("Enter your DMR ID in the Anytone CPS (Radio ID List) and choose it on the channels after importing; plungle does not make up an ID."),
        );
    }
}

// --- rendering -------------------------------------------------------------------------------------

/// Cells by lowercase column name.
#[derive(Default)]
struct Cells(HashMap<String, String>);

impl Cells {
    fn put(&mut self, column: &str, value: impl Into<String>) {
        self.0.insert(column.trim().to_lowercase(), value.into());
    }

    fn take(&mut self, column: &str) -> Option<String> {
        self.0.remove(&column.trim().to_lowercase())
    }
}

/// The columns to write and the header line, for a file whose canonical columns are `canonical`.
/// A header that differed from the usual one when read is written back unchanged; otherwise the
/// usual header plus a column for each extra no canonical column covers.
fn layout(
    d: &Dialect,
    codeplug: &Codeplug,
    file: &str,
    canonical: &[&str],
    modeled: &[&str],
    item_extras: &[&Extras],
    diags: &mut Diagnostics,
) -> (Vec<String>, String) {
    if let Some(raw) = extra(&codeplug.extras, &header_key(file)) {
        let mut scratch = Diagnostics::new();
        if let Some(table) = csv_util::read_table(file, raw, &mut scratch) {
            let columns: Vec<String> = table
                .header()
                .iter()
                .enumerate()
                .map(|(i, name)| {
                    // A blank header cell is a known quirk (the D578UV CPS's "B Channel"): it
                    // stands for the usual column at that position.
                    match (name.trim().is_empty(), canonical.get(i)) {
                        (true, Some(usual)) if canonical.len() == table.header().len() => {
                            usual.to_string()
                        }
                        _ => name.clone(),
                    }
                })
                .collect();
            return add_missing_columns(file, columns, raw.to_string(), modeled, diags);
        }
    }
    let mut columns: Vec<String> = canonical.iter().map(|c| c.to_string()).collect();
    let mut unknown = BTreeSet::new();
    for extras in item_extras {
        if let Some(own) = extras.get(d.driver_id) {
            unknown.extend(
                own.keys()
                    .filter(|k| !Dialect::knows_column(canonical, k))
                    .cloned(),
            );
        }
    }
    columns.extend(unknown);
    let line = quote_all(&columns);
    (columns, line)
}

/// A kept header may lack columns plungle computes (an older CPS, or a hand-edited file); their
/// cells would be silently dropped, including "PTT Prohibit", which decides whether a channel may
/// transmit. They are added to the header instead, and the addition is reported.
fn add_missing_columns(
    file: &str,
    mut columns: Vec<String>,
    mut header: String,
    modeled: &[&str],
    diags: &mut Diagnostics,
) -> (Vec<String>, String) {
    let has = |columns: &[String], name: &str| columns.iter().any(|c| csv_util::same_name(c, name));
    let mut added: Vec<String> = Vec::new();
    for name in modeled {
        // The Alinco spelling of "PTT Prohibit" is the same column.
        let alias = *name == "PTT Prohibit" && has(&columns, CH_TX_PROHIBIT);
        if !has(&columns, name) && !alias {
            columns.push(name.to_string());
            added.push(name.to_string());
        }
    }
    if !added.is_empty() {
        header.push(',');
        header.push_str(&quote_all(&added));
        diags.push(
            Diagnostic::new(
                Code::DefaultApplied,
                format!(
                    "{file} has no column {}; {} added to the header so that no data is lost",
                    added
                        .iter()
                        .map(|a| format!("\"{a}\""))
                        .collect::<Vec<_>>()
                        .join(", "),
                    if added.len() == 1 {
                        "it was"
                    } else {
                        "they were"
                    }
                ),
            )
            .file(file),
        );
    }
    (columns, header)
}

/// One row: for each column, the computed cell, else the item's extra of that name, else the
/// CPS default. A column name repeated in the header gets no second cell (a quirk of the D578UV
/// CPS: its RadioIDList.CSV header has two "Name" columns but rows have one).
fn build_row(
    columns: &[String],
    mut cells: Cells,
    extras: &Extras,
    default: &dyn Fn(&str) -> Option<String>,
    driver_id: &str,
) -> String {
    let own = extras.get(driver_id);
    let mut seen: HashSet<String> = HashSet::new();
    let mut row = Vec::with_capacity(columns.len());
    for column in columns {
        let key = column.trim().to_lowercase();
        if !seen.insert(key) {
            continue;
        }
        let value = cells
            .take(column)
            .or_else(|| own.and_then(|o| o.get(column.trim())).cloned())
            .or_else(|| default(column.trim()))
            .unwrap_or_default();
        row.push(value);
    }
    quote_all(&row)
}

/// The header and the rows as the text of a file (LF line ends).
fn file_text(header: &str, rows: &[String], tail: &[String]) -> String {
    let mut text = String::new();
    text.push_str(header);
    text.push('\n');
    for line in rows.iter().chain(tail) {
        text.push_str(line);
        text.push('\n');
    }
    text
}

/// Channel numbers (slots) for the rows: kept numbers while they move forward, else the next one.
/// Numbers above 4000 would collide with the VFO A/B rows (4001, 4002), so if kept numbers would
/// pass it, every channel is numbered 1, 2, 3, ... and that is reported.
fn assign_numbers(d: &Dialect, channels: &[PlannedChannel], diags: &mut Diagnostics) -> Vec<u64> {
    let mut numbers = Vec::with_capacity(channels.len());
    let mut previous = 0u64;
    let mut overflow = false;
    for p in channels {
        let number = extra(&p.channel.extras, CH_NUMBER_KEY)
            .and_then(|n| n.parse::<u64>().ok())
            .filter(|n| *n > previous)
            .unwrap_or(previous + 1);
        overflow |= number > MAX_CHANNEL_NUMBER;
        numbers.push(number);
        previous = number;
    }
    if overflow {
        diags.push(
            Diagnostic::new(
                Code::DefaultApplied,
                format!(
                    "The channel numbers kept from the CPS would go past {MAX_CHANNEL_NUMBER}, where the VFO entries are; the channels were numbered 1, 2, 3, ... instead"
                ),
            )
            .file(d.channel_file)
            .column("No."),
        );
        return (1..=channels.len() as u64).collect();
    }
    numbers
}

struct Output<'a> {
    d: &'a Dialect,
    codeplug: &'a Codeplug,
    talkgroups: &'a [PlannedTalkgroup<'a>],
    talkgroup_names: HashMap<Id, &'a PlannedTalkgroup<'a>>,
    radio_names: &'a HashMap<Id, String>,
    list_names: &'a HashMap<Id, String>,
    scan_names: &'a HashMap<Id, String>,
    channel_members: &'a HashMap<Id, Member>,
    model: &'a NameIndex,
    first_contact: Option<(String, String, String)>,
    first_radio: Option<String>,
    rx_group_members: &'a [Group<'a>],
}

impl Output<'_> {
    fn talkgroups_file_name(&self) -> &str {
        extra(&self.codeplug.extras, TALKGROUPS_FILE_KEY)
            .and_then(|name| {
                self.d
                    .talkgroups_files
                    .iter()
                    .find(|n| n.eq_ignore_ascii_case(name))
                    .copied()
            })
            .unwrap_or(self.d.talkgroups_files[0])
    }

    fn radio_id_file(&self, radio_ids: &[PlannedRadioId], diags: &mut Diagnostics) -> String {
        let extras: Vec<&Extras> = radio_ids.iter().map(|p| &p.radio_id.extras).collect();
        let (columns, header) = layout(
            self.d,
            self.codeplug,
            self.d.radio_ids_file,
            self.d.radio_id_columns,
            MODELED_RADIO_ID,
            &extras,
            diags,
        );
        let rows: Vec<String> = radio_ids
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let mut cells = Cells::default();
                cells.put("No.", (i + 1).to_string());
                cells.put("Radio ID", p.radio_id.number.value().to_string());
                cells.put("Name", p.name.clone());
                build_row(
                    &columns,
                    cells,
                    &p.radio_id.extras,
                    &|_| None,
                    self.d.driver_id,
                )
            })
            .collect();
        file_text(&header, &rows, &[])
    }

    fn talkgroup_file(&self, diags: &mut Diagnostics) -> String {
        let extras: Vec<&Extras> = self
            .talkgroups
            .iter()
            .map(|p| &p.talkgroup.extras)
            .collect();
        let (columns, header) = layout(
            self.d,
            self.codeplug,
            self.talkgroups_file_name(),
            self.d.talkgroup_columns,
            MODELED_TALKGROUP,
            &extras,
            diags,
        );
        let rows: Vec<String> = self
            .talkgroups
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let t = p.talkgroup;
                let mut cells = Cells::default();
                cells.put("No.", (i + 1).to_string());
                cells.put("Radio ID", t.number.value().to_string());
                cells.put("Name", p.name.clone());
                cells.put("Call Type", vocab::call_type_text(t.call_type));
                // An alert kept from the CPS (e.g. a spelling other than "Online Alert") wins.
                if t.alert {
                    let kept = extra(&t.extras, "Call Alert").unwrap_or(ALERT_ON);
                    cells.put("Call Alert", kept);
                } else {
                    cells.put("Call Alert", "None");
                }
                build_row(&columns, cells, &t.extras, &|_| None, self.d.driver_id)
            })
            .collect();
        file_text(&header, &rows, &[])
    }

    fn rx_group_file(&self, groups: &[Group], diags: &mut Diagnostics) -> String {
        let extras: Vec<&Extras> = groups.iter().map(|g| g.extras).collect();
        let (columns, header) = layout(
            self.d,
            self.codeplug,
            self.d.rx_group_file,
            self.d.rx_group_columns,
            MODELED_RX_GROUP,
            &extras,
            diags,
        );
        let rows: Vec<String> = groups
            .iter()
            .enumerate()
            .map(|(i, g)| {
                let mut cells = Cells::default();
                cells.put("No.", (i + 1).to_string());
                cells.put("Group Name", g.name.clone());
                cells.put("Contact", join_members(&g.members, |m| &m.name));
                cells.put("Contact TG/DMR ID", join_members(&g.members, |m| &m.first));
                build_row(&columns, cells, g.extras, &|_| None, self.d.driver_id)
            })
            .collect();
        file_text(&header, &rows, &[])
    }

    fn scan_list_file(&self, groups: &[Group], diags: &mut Diagnostics) -> String {
        let extras: Vec<&Extras> = groups.iter().map(|g| g.extras).collect();
        let (columns, header) = layout(
            self.d,
            self.codeplug,
            self.d.scan_list_file,
            self.d.scan_list_columns,
            MODELED_SCAN_LIST,
            &extras,
            diags,
        );
        let defaults = self.d.scan_list_defaults;
        let default = |column: &str| {
            defaults
                .iter()
                .find(|(c, _)| csv_util::same_name(c, column))
                .map(|(_, v)| v.to_string())
        };
        let rows: Vec<String> = groups
            .iter()
            .enumerate()
            .map(|(i, g)| {
                let mut cells = Cells::default();
                cells.put("No.", (i + 1).to_string());
                cells.put("Scan List Name", g.name.clone());
                cells.put("Scan Channel Member", join_members(&g.members, |m| &m.name));
                cells.put(
                    "Scan Channel Member RX Frequency",
                    join_members(&g.members, |m| &m.first),
                );
                cells.put(
                    "Scan Channel Member TX Frequency",
                    join_members(&g.members, |m| &m.second),
                );
                build_row(&columns, cells, g.extras, &default, self.d.driver_id)
            })
            .collect();
        file_text(&header, &rows, &[])
    }

    fn zone_file(&self, groups: &[Group], diags: &mut Diagnostics) -> String {
        let extras: Vec<&Extras> = groups.iter().map(|g| g.extras).collect();
        let (columns, header) = layout(
            self.d,
            self.codeplug,
            self.d.zone_file,
            self.d.zone_columns,
            MODELED_ZONE,
            &extras,
            diags,
        );
        let default =
            |column: &str| csv_util::same_name(column, "Zone Hide").then(|| "0".to_string());
        let rows: Vec<String> = groups
            .iter()
            .enumerate()
            .map(|(i, g)| {
                let mut cells = Cells::default();
                cells.put("No.", (i + 1).to_string());
                cells.put("Zone Name", g.name.clone());
                cells.put("Zone Channel Member", join_members(&g.members, |m| &m.name));
                cells.put(
                    "Zone Channel Member RX Frequency",
                    join_members(&g.members, |m| &m.first),
                );
                cells.put(
                    "Zone Channel Member TX Frequency",
                    join_members(&g.members, |m| &m.second),
                );
                // The zone's two selected channels: kept ones if they still exist, else the
                // first two members.
                let first = g.members.first();
                let second = g.members.get(1).or(first);
                for (key, prefix, fallback) in [
                    (ZONE_A_KEY, "A Channel", first),
                    (ZONE_B_KEY, "B Channel", second),
                ] {
                    let chosen = extra(g.extras, key)
                        .and_then(|id| self.channel_members.get(&Id::new(id)))
                        .or(fallback);
                    cells.put(prefix, chosen.map_or("", |m| m.name.as_str()));
                    cells.put(
                        &format!("{prefix} RX Frequency"),
                        chosen.map_or("", |m| m.first.as_str()),
                    );
                    cells.put(
                        &format!("{prefix} TX Frequency"),
                        chosen.map_or("", |m| m.second.as_str()),
                    );
                }
                // The kept A/B ids are not CSV cells.
                let mut own = g.extras.clone();
                if let Some(values) = own.get_mut(self.d.driver_id) {
                    values.remove(ZONE_A_KEY);
                    values.remove(ZONE_B_KEY);
                }
                build_row(&columns, cells, &own, &default, self.d.driver_id)
            })
            .collect();
        file_text(&header, &rows, &[])
    }

    fn channel_file(&self, channels: &[PlannedChannel], diags: &mut Diagnostics) -> String {
        let extras: Vec<&Extras> = channels.iter().map(|p| &p.channel.extras).collect();
        let (columns, header) = layout(
            self.d,
            self.codeplug,
            self.d.channel_file,
            self.d.channel_columns,
            MODELED_CHANNEL,
            &extras,
            diags,
        );
        let newer = self.d.is_newer_layout(&columns);
        let mut rows = Vec::with_capacity(channels.len());
        let numbers = assign_numbers(self.d, channels, diags);
        let mut default_power: Vec<String> = Vec::new();
        for (p, number) in channels.iter().zip(numbers) {
            let digital = matches!(p.channel.mode, Mode::Dmr(_));
            let cells = self.channel_cells(p, number, &mut default_power, diags);
            let default = |column: &str| match self.d.channel_column(newer, column, digital) {
                ColumnKind::Default(v) => Some(v.to_string()),
                _ => None,
            };
            rows.push(build_row(
                &columns,
                cells,
                &p.channel.extras,
                &default,
                self.d.driver_id,
            ));
        }
        if !default_power.is_empty() {
            let lowest = self.d.power_levels.first().map_or("Low", |(n, _)| *n);
            diags.push(
                Diagnostic::new(
                    Code::ValueChanged,
                    format!(
                        "{} channel(s) have no power setting; the lowest level ({lowest}) was written so that none transmits with more power than intended: {}",
                        default_power.len(),
                        list_some(&default_power)
                    ),
                )
                .file(self.d.channel_file)
                .column("Transmit Power")
                .help("Set a power in the source codeplug, or on the channels in the Anytone CPS."),
            );
        }
        if newer && !channels.is_empty() {
            diags.push(
                Diagnostic::new(
                    Code::ValueChanged,
                    "The power names Low, Mid, High and Turbo were chosen from AT-D878UV wattages (1, 2.5, 5 and 7 W), but this file uses the D578UV layout, and a D578UV transmits much more at each level",
                )
                .file(self.d.channel_file)
                .column("Transmit Power")
                .help("Check the power on the radio before transmitting."),
            );
        }
        let vfo: Vec<String> = extra(&self.codeplug.extras, VFO_ROWS_KEY)
            .map(|text| text.lines().map(str::to_string).collect())
            .unwrap_or_default();
        file_text(&header, &rows, &vfo)
    }

    /// The computed cells of one channel row (the rest come from extras and defaults).
    fn channel_cells(
        &self,
        p: &PlannedChannel,
        number: u64,
        default_power: &mut Vec<String>,
        diags: &mut Diagnostics,
    ) -> Cells {
        let channel = p.channel;
        let file = self.d.channel_file;
        let digital = matches!(channel.mode, Mode::Dmr(_));
        let mut cells = Cells::default();
        cells.put("No.", number.to_string());
        cells.put("Channel Name", p.name.clone());
        cells.put("Receive Frequency", p.rx.format_mhz(5));
        cells.put("Transmit Frequency", p.tx.format_mhz(5));

        // A mixed-mode channel from the CPS keeps its type while its transmit mode is unchanged.
        let kept_type = extra(&channel.extras, "Channel Type")
            .and_then(|t| vocab::parse_channel_type(t).ok())
            .filter(|t| t.tx_digital() == digital);
        let channel_type = kept_type.unwrap_or(if digital {
            ChannelType::Digital
        } else {
            ChannelType::Analog
        });
        cells.put("Channel Type", channel_type.text());

        let power = match channel.power {
            // The model leaves it to the radio: never more than the lowest level.
            Power::Default => {
                default_power.push(channel.name.clone());
                self.d
                    .power_levels
                    .first()
                    .map_or("Low", |(name, _)| *name)
                    .to_string()
            }
            Power::Milliwatts(mw) => self.power_name(channel, mw, diags),
        };
        cells.put("Transmit Power", power);
        let prohibit = if channel.rx_only { "On" } else { "Off" };
        cells.put("PTT Prohibit", prohibit);
        cells.put(CH_TX_PROHIBIT, prohibit);

        let (permit, used) = vocab::permit_cell(digital, channel.tx_permit);
        if used != channel.tx_permit {
            diags.push(changed(
                file,
                channel,
                "Busy Lock/TX Permit",
                "tx_permit",
                format!(
                    "The Anytone CPS has no \"{}\" setting for {} channels; \"{}\" is used, which only transmits when the channel is clear",
                    permit_words(channel.tx_permit),
                    if digital { "digital" } else { "analog" },
                    permit_words(used)
                ),
                (permit_words(channel.tx_permit), permit_words(used)),
            ));
        }
        cells.put("Busy Lock/TX Permit", permit);

        let scan_list = match &channel.scan.scan_list {
            None => "None".to_string(),
            Some(id) => match self.scan_names.get(id) {
                Some(name) => name.clone(),
                None => {
                    let target = self
                        .model
                        .name(ItemKind::ScanList, id)
                        .unwrap_or(id.as_str());
                    diags.push(
                        Diagnostic::new(
                            Code::ReferenceDropped,
                            format!(
                                "Channel \"{}\" no longer uses the scan list \"{target}\" because it is not in the output",
                                channel.name
                            ),
                        )
                        .file(file)
                        .item(ItemKind::Channel, channel.id.as_str(), &channel.name)
                        .change(target, "None"),
                    );
                    "None".to_string()
                }
            },
        };
        cells.put("Scan List", scan_list);

        match &channel.mode {
            Mode::Fm(fm) => self.fm_cells(channel, fm, &mut cells, diags),
            Mode::Dmr(dmr) => {
                cells.put("Color Code", dmr.color_code.value().to_string());
                cells.put("Slot", u8::from(dmr.timeslot).to_string());
                let rx_group = match &dmr.talkgroup_list {
                    None => "None".to_string(),
                    Some(id) => self.list_names.get(id).cloned().unwrap_or_else(|| {
                        let target = self
                            .model
                            .name(ItemKind::TalkgroupList, id)
                            .unwrap_or(id.as_str());
                        diags.push(
                            Diagnostic::new(
                                Code::ReferenceDropped,
                                format!(
                                    "Channel \"{}\" no longer uses the receive group list \"{target}\" because it is not in the output",
                                    channel.name
                                ),
                            )
                            .file(file)
                            .item(ItemKind::Channel, channel.id.as_str(), &channel.name)
                            .change(target, "None"),
                        );
                        "None".to_string()
                    }),
                };
                cells.put("Receive Group List", rx_group);
                self.contact_cells(channel, dmr, &mut cells, diags);
                // The radio ID: the channel's own, else a kept one, else the first.
                let radio = dmr
                    .radio_id
                    .as_ref()
                    .and_then(|id| self.radio_names.get(id).cloned())
                    .or_else(|| extra(&channel.extras, "Radio ID").map(str::to_string))
                    .or_else(|| self.first_radio.clone())
                    .unwrap_or_default();
                if let Some(id) = &dmr.radio_id
                    && !self.radio_names.contains_key(id)
                {
                    let target = self
                        .model
                        .name(ItemKind::RadioId, id)
                        .unwrap_or(id.as_str());
                    diags.push(
                        Diagnostic::new(
                            Code::ReferenceDropped,
                            format!(
                                "Channel \"{}\" no longer uses the radio ID \"{target}\" because it is not in the output; \"{radio}\" is used instead",
                                channel.name
                            ),
                        )
                        .file(file)
                        .item(ItemKind::Channel, channel.id.as_str(), &channel.name)
                        .change(target, &radio),
                    );
                }
                cells.put("Radio ID", radio);
            }
            Mode::Am(_) => {}
        }
        if !digital {
            // The CPS fills analog channels with its first contact and first radio ID.
            if extra(&channel.extras, "Contact").is_none() {
                let (name, call_type, id) = self.first_contact.clone().unwrap_or_default();
                cells.put("Contact", name);
                cells.put("Contact Call Type", call_type);
                cells.put("Contact TG/DMR ID", id);
            }
            if extra(&channel.extras, "Radio ID").is_none() {
                cells.put("Radio ID", self.first_radio.clone().unwrap_or_default());
            }
        }
        cells
    }

    fn power_name(&self, channel: &Channel, requested: u32, diags: &mut Diagnostics) -> String {
        let levels = self.d.power_levels;
        // The highest level that does not exceed the request (REQUIREMENTS R-CONV-03).
        let best = levels.iter().rev().find(|(_, mw)| *mw <= requested);
        let (name, level, more_than_requested) = match best {
            Some((name, mw)) => (*name, *mw, false),
            None => {
                let (name, mw) = levels.first().copied().unwrap_or(("Low", 0));
                (name, mw, true)
            }
        };
        if level != requested {
            let used = format!("{name} ({})", Power::Milliwatts(level));
            let message = if more_than_requested {
                format!(
                    "Power {} is below the lowest Anytone level; {used} is used, which is more than requested",
                    Power::Milliwatts(requested)
                )
            } else {
                format!(
                    "Power {} is not an Anytone level; {used}, the highest level that does not exceed it, is used",
                    Power::Milliwatts(requested)
                )
            };
            diags.push(changed(
                self.d.channel_file,
                channel,
                "Transmit Power",
                "power",
                message,
                (&Power::Milliwatts(requested).to_string(), &used),
            ));
        }
        name.to_string()
    }

    /// Bandwidth, tones and squelch mode of an analog channel.
    fn fm_cells(
        &self,
        channel: &Channel,
        fm: &FmSettings,
        cells: &mut Cells,
        diags: &mut Diagnostics,
    ) {
        let file = self.d.channel_file;
        let (bandwidth, text) = if fm.bandwidth >= FmSettings::WIDE {
            (FmSettings::WIDE, "25K")
        } else {
            (FmSettings::NARROW, "12.5K")
        };
        if fm.bandwidth != bandwidth {
            diags.push(changed(
                file,
                channel,
                "Band Width",
                "bandwidth",
                format!("The Anytone CPS only has 12.5K and 25K channels; {text} is used"),
                (&fm.bandwidth.to_string(), &bandwidth.to_string()),
            ));
        }
        cells.put("Band Width", text);

        // Tones outside what the CPS can hold are dropped (reported); the one custom tone a
        // channel can have is shared by receive and transmit.
        let mut rx = self.usable_tone(channel, "CTCSS/DCS Decode", "rx_tone", fm.rx_tone, diags);
        let tx = self.usable_tone(channel, "CTCSS/DCS Encode", "tx_tone", fm.tx_tone, diags);
        let custom = |tone: Option<Tone>| match tone {
            Some(Tone::Ctcss(t)) if !vocab::in_tone_list(t) => Some(t),
            _ => None,
        };
        if let (Some(r), Some(t)) = (custom(rx), custom(tx))
            && r != t
        {
            diags.push(changed(
                file,
                channel,
                "CTCSS/DCS Decode",
                "rx_tone",
                format!("The Anytone CPS can hold only one custom CTCSS tone per channel; the receive tone {} Hz was dropped and the transmit tone {} Hz kept", r.format_hz(), t.format_hz()),
                (&vocab::tone_text(rx), "Off"),
            ));
            rx = None;
        }
        if let Some(c) = custom(rx).or(custom(tx)) {
            cells.put("Custom CTCSS", c.format_hz());
        }
        let decode = if rx.is_some() {
            vocab::tone_text(rx)
        } else {
            extra(&channel.extras, "CTCSS/DCS Decode")
                .unwrap_or("Off")
                .to_string()
        };
        cells.put("CTCSS/DCS Decode", decode);
        cells.put("CTCSS/DCS Encode", vocab::tone_text(tx));
        let mode = if rx.is_some() {
            "CTCSS/DCS"
        } else {
            extra(&channel.extras, "Squelch Mode").unwrap_or("Carrier")
        };
        cells.put("Squelch Mode", mode);
    }

    fn usable_tone(
        &self,
        channel: &Channel,
        column: &str,
        field: &str,
        tone: Option<Tone>,
        diags: &mut Diagnostics,
    ) -> Option<Tone> {
        if let Some(Tone::Ctcss(t)) = tone
            && !vocab::tone_is_writable(t)
        {
            diags.push(changed(
                self.d.channel_file,
                channel,
                column,
                field,
                format!("The CTCSS tone {t} is outside what the Anytone CPS can hold (62.5-254.1 Hz and custom tones from 50 to 260 Hz); no tone is used"),
                (&t.to_string(), "Off"),
            ));
            return None;
        }
        tone
    }

    /// Contact, call type and DMR ID of a digital channel.
    fn contact_cells(
        &self,
        channel: &Channel,
        dmr: &crate::model::DmrSettings,
        cells: &mut Cells,
        diags: &mut Diagnostics,
    ) {
        let planned = dmr
            .talkgroup
            .as_ref()
            .and_then(|id| self.talkgroup_names.get(id).copied());
        if let Some(id) = &dmr.talkgroup
            && planned.is_none()
        {
            let target = self
                .model
                .name(ItemKind::Talkgroup, id)
                .unwrap_or(id.as_str());
            diags.push(
                Diagnostic::new(
                    Code::ReferenceDropped,
                    format!(
                        "Channel \"{}\" no longer refers to the talkgroup \"{target}\" because it is not in the output",
                        channel.name
                    ),
                )
                .file(self.d.channel_file)
                .item(ItemKind::Channel, channel.id.as_str(), &channel.name)
                .change(target, "None"),
            );
        }
        // No transmit contact: the Anytone CPS wants one, so use the first of the receive group
        // list.
        let from_list = || {
            let list = dmr.talkgroup_list.as_ref()?;
            let group = self.rx_group_members.iter().find(|g| g.id == list)?;
            let first = group.members.first()?;
            self.talkgroups.iter().find(|t| {
                t.name == first.name && t.talkgroup.number.value().to_string() == first.first
            })
        };
        let chosen = match planned {
            Some(p) => Some(p),
            None => {
                let found = from_list();
                if let Some(p) = found {
                    diags.push(
                        Diagnostic::new(
                            Code::ValueChanged,
                            format!(
                                "Channel \"{}\" has no transmit contact; the Anytone CPS wants one, so the first contact of its receive group list, \"{}\", was written",
                                channel.name, p.name
                            ),
                        )
                        .file(self.d.channel_file)
                        .column("Contact")
                        .item(ItemKind::Channel, channel.id.as_str(), &channel.name)
                        .field("talkgroup")
                        .change("none", &p.name)
                        .help("Check which talkgroup this channel transmits to."),
                    );
                }
                found
            }
        };
        match chosen {
            Some(p) => {
                cells.put("Contact", p.name.clone());
                cells.put(
                    "Contact Call Type",
                    vocab::call_type_text(p.talkgroup.call_type),
                );
                cells.put("Contact TG/DMR ID", p.talkgroup.number.value().to_string());
            }
            None => {
                cells.put("Contact", "");
                cells.put("Contact Call Type", "");
                cells.put("Contact TG/DMR ID", "");
            }
        }
    }
}

fn join_members(members: &[Member], field: impl Fn(&Member) -> &String) -> String {
    members
        .iter()
        .map(field)
        .cloned()
        .collect::<Vec<_>>()
        .join("|")
}

/// A TX permit setting in words a radio operator would use.
fn permit_words(permit: TxPermit) -> &'static str {
    match permit {
        TxPermit::Always => "always",
        TxPermit::ChannelFree => "channel free",
        TxPermit::DifferentTone => "different tone",
        TxPermit::SameColorCode => "same color code",
        TxPermit::DifferentColorCode => "different color code",
    }
}
