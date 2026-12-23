//! Reading qdmr YAML into the shared model.
//!
//! The file is read as a [`Node`] tree, then each section is converted in dependency order
//! (radio IDs, contacts, group lists, scan lists, channels, zones). Elements refer to each other
//! by qdmr id; here those become model ids. Anything the model has no field for is kept as YAML
//! text in `extras` (see the module documentation of `qdmr`).

use std::collections::{BTreeMap, HashMap};

use super::yaml::{self, Map, Node};
use super::{Dialect, yaml_files};
use crate::diagnostics::{Code, Diagnostic, Diagnostics, Fatal, ItemKind, Severity};
use crate::drivers::{Detection, ParseOptions};
use crate::model::{
    AmSettings, CallType, Channel, ChannelScan, Codeplug, DmrSettings, Extras, FmSettings, Id,
    IdAllocator, Mode, ModeKind, Provenance, RadioId, ScanList, Talkgroup, TalkgroupList, TxPermit,
    Zone,
};
use crate::package::FileSet;
use crate::text::{self, TextEncoding};
use crate::values::{
    ColorCode, CtcssTone, DcsCode, DcsPolarity, DmrNumber, Frequency, Power, Squelch, Timeout,
    Timeslot, Tone,
};

/// Power level names, lowest first (the wattage of each differs per radio).
pub(super) const POWER_LEVELS: [&str; 5] = ["Min", "Low", "Mid", "High", "Max"];

/// Top-level keys read into model items; every other non-empty key is kept as is.
const MODELED_SECTIONS: [&str; 8] = [
    "version",
    "settings",
    "radioIDs",
    "contacts",
    "groupLists",
    "channels",
    "zones",
    "scanLists",
];

/// Channel keys the model covers (or that are kept under a special name); the rest are kept.
pub(super) const COMMON_CHANNEL_KEYS: [&str; 10] = [
    "id",
    "name",
    "rxFrequency",
    "txFrequency",
    "rxOnly",
    "admit",
    "timeout",
    "power",
    "scanList",
    "scanListRef",
];
pub(super) const DMR_CHANNEL_KEYS: [&str; 5] =
    ["colorCode", "timeSlot", "contact", "groupList", "radioId"];
pub(super) const FM_CHANNEL_KEYS: [&str; 4] = ["bandwidth", "rxTone", "txTone", "squelch"];
pub(super) const AM_CHANNEL_KEYS: [&str; 1] = ["squelch"];

/// `openGD77` keys read into the model; others are kept when not at their default.
pub(super) const SCAN_SKIP_KEYS: [&str; 2] = ["scanZoneSkip", "scanAllSkip"];
/// What qdmr/RadioFoundry write for `openGD77` keys that are not in the model, so a value equal
/// to its default is not kept (the writer writes the default again).
pub(super) const OPENGD77_DEFAULTS: [(&str, &str); 5] = [
    ("beep", "true"),
    ("powerSave", "true"),
    ("location", "\"\""),
    ("talkerAliasTS1", "None"),
    ("talkerAliasTS2", "None"),
];
pub(super) const CONTACT_OPENGD77_DEFAULTS: [(&str, &str); 1] = [("timeSlotOverride", "None")];

/// Reads the package's qdmr YAML file into a codeplug.
pub fn parse(
    d: &Dialect,
    files: &FileSet,
    options: &ParseOptions,
    diags: &mut Diagnostics,
) -> Result<Codeplug, Fatal> {
    let file = choose_file(d, files, diags)?;
    if file.bytes.len() > yaml::MAX_BYTES {
        return Err(wrong_format(&file.path, 1, "the file is too large to be a codeplug").into());
    }
    let decoded = text::decode(
        &file.path,
        &file.bytes,
        TextEncoding::UTF_8,
        options.encoding,
        diags,
    )?;
    let doc = yaml::parse(&decoded.text).map_err(|e| {
        wrong_format(
            &file.path,
            e.line,
            &format!("not valid YAML: {}", e.message),
        )
    })?;
    let Some(root) = doc.as_map() else {
        return Err(wrong_format(
            &file.path,
            1,
            "the file is not a codeplug (it is not a mapping)",
        )
        .into());
    };
    let sections = ["channels", "contacts", "radioIDs", "groupLists", "zones"];
    if !sections.iter().any(|s| root.get(s).is_some()) {
        return Err(wrong_format(
            &file.path,
            root.line,
            "the file has no channels, contacts, radio IDs, group lists or zones",
        )
        .into());
    }
    let mut reader = Reader {
        d,
        file: &file.path,
        diags,
    };
    Ok(reader.codeplug(root))
}

fn wrong_format(file: &str, line: usize, problem: &str) -> Diagnostic {
    Diagnostic::new(
        Code::WrongFormat,
        format!("{file} is not a qdmr codeplug: {problem}"),
    )
    .file(file)
    .line(line as u64)
    .help(
        "Give plungle the YAML file saved by qdmr or the RadioFoundry Codeplug Editor \
         (it starts with `version:` and has `channels:`).",
    )
}

/// The YAML file to read; other YAML files are reported as unused.
fn choose_file<'a>(
    d: &Dialect,
    files: &'a FileSet,
    diags: &mut Diagnostics,
) -> Result<&'a crate::package::File, Fatal> {
    let candidates = yaml_files(files);
    // Prefer a file that looks like qdmr; among those, the shortest path.
    let chosen = candidates
        .iter()
        .copied()
        .find(|f| super::detect_file(d, f) >= Detection::Likely)
        .or_else(|| candidates.first().copied());
    let Some(chosen) = chosen else {
        let found: Vec<&str> = files.iter().map(|f| f.path.as_str()).take(8).collect();
        return Err(Diagnostic::new(
            Code::MissingFile,
            format!(
                "No qdmr YAML file was found in the files you gave plungle (found: {})",
                if found.is_empty() {
                    "no files".to_string()
                } else {
                    found.join(", ")
                }
            ),
        )
        .file(super::OUTPUT_FILE)
        .help(format!(
            "Save the codeplug as a qdmr YAML file in {} and give plungle that .yaml file.",
            d.program
        ))
        .into());
    };
    for file in files.iter().filter(|f| f.path != chosen.path) {
        diags.push(
            Diagnostic::new(
                Code::UnusedFile,
                format!(
                    "{} was not used; the codeplug is read from {}",
                    file.path, chosen.path
                ),
            )
            .file(&file.path),
        );
    }
    Ok(chosen)
}

// --- helpers ---------------------------------------------------------------------------------

/// Which item a diagnostic is about.
#[derive(Clone)]
struct Who {
    kind: ItemKind,
    line: usize,
    id: Id,
    name: String,
}

/// An element like `{dmr: {...}}`: its type word, its contents, and where it starts.
fn element(node: &Node) -> Option<(&str, &Map, usize)> {
    let outer = node.as_map()?;
    match outer.entries.as_slice() {
        [(kind, Node::Map(inner))] => Some((kind, inner, outer.line)),
        _ => None,
    }
}

/// A number with an optional unit: "439.5625 MHz", "3 min", "45", "146.52000000000001".
fn quantity(text: &str) -> Option<(f64, String)> {
    let t = text.trim();
    let end = t
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(t.len());
    let (number, unit) = t.split_at_checked(end)?;
    Some((yaml::number(number)?, unit.trim().to_lowercase()))
}

/// "439.5625 MHz", "145500 kHz", "1.2 GHz", "146520000 Hz", or a bare number of MHz.
fn frequency(node: &Node) -> Result<Frequency, String> {
    let text = node.scalar().ok_or("it is missing")?;
    let (value, unit) = quantity(text).ok_or(format!("\"{text}\" is not a frequency"))?;
    let scale = match unit.as_str() {
        "" | "mhz" => 1e6,
        "khz" => 1e3,
        "hz" => 1.0,
        "ghz" => 1e9,
        _ => {
            return Err(format!(
                "\"{text}\" has an unknown unit (use Hz, kHz, MHz or GHz)"
            ));
        }
    };
    // 1 Hz resolution is exact for every value qdmr writes (its floats are only off by 1e-14).
    let hz = (value * scale).round();
    if !(1.0..1e11).contains(&hz) {
        return Err(format!("\"{text}\" is not a usable frequency"));
    }
    Ok(Frequency::from_hz(hz as u64))
}

/// "3 min", "45 s", "500 ms", a bare number of seconds, `infinite`/`off`/`0`, or `!default`.
fn timeout(node: &Node) -> Result<Timeout, String> {
    let text = match node {
        Node::Default | Node::Null => return Ok(Timeout::Default),
        other => other.scalar().ok_or("it is not a duration")?,
    };
    if ["infinite", "off", "none", "disabled"].contains(&text.trim().to_lowercase().as_str()) {
        return Ok(Timeout::Off);
    }
    let (value, unit) = quantity(text).ok_or(format!("\"{text}\" is not a duration"))?;
    let scale = match unit.as_str() {
        "" | "s" | "sec" => 1.0,
        "ms" => 0.001,
        "min" => 60.0,
        "h" => 3600.0,
        _ => {
            return Err(format!(
                "\"{text}\" has an unknown unit (use ms, s, min or h)"
            ));
        }
    };
    let seconds = value * scale;
    if seconds == 0.0 {
        return Ok(Timeout::Off);
    }
    // At least one second, so a tiny timeout does not turn into "no timeout".
    let seconds = seconds.round().clamp(1.0, f64::from(u32::MAX));
    Ok(Timeout::Seconds(seconds as u32))
}

/// `{ctcss: 67}`, `{ctcss: 67 Hz}`, `{dcs: 23}`, `{dcs: -754}` (negative: inverted), or nothing.
fn tone(node: Option<&Node>) -> Result<Option<Tone>, String> {
    let node = match node {
        None | Some(Node::Null) => return Ok(None),
        Some(node) => node,
    };
    if let Some(ctcss) = node.get("ctcss") {
        let text = ctcss.scalar().unwrap_or_default();
        let (hz, unit) = quantity(text).ok_or(format!("\"{text}\" is not a CTCSS frequency"))?;
        if !(unit.is_empty() || unit == "hz") {
            return Err(format!("\"{text}\" is not a CTCSS frequency in Hz"));
        }
        // qdmr's floats ("250.300003") are single-precision noise; tones have 0.1 Hz resolution.
        let dhz = (hz * 10.0).round().clamp(0.0, f64::from(u16::MAX));
        return CtcssTone::from_decihertz(dhz as u16)
            .map(|t| Some(Tone::Ctcss(t)))
            .map_err(|e| e.0);
    }
    if let Some(dcs) = node.get("dcs") {
        let text = dcs.scalar().unwrap_or_default().trim();
        // A minus sign marks an inverted code (the manual); some qdmr files write `i037` instead.
        let (digits, polarity) = match text.strip_prefix(['-', 'i', 'I']) {
            Some(rest) => (rest, DcsPolarity::Inverted),
            None => (text.strip_prefix('+').unwrap_or(text), DcsPolarity::Normal),
        };
        return DcsCode::new(digits, polarity)
            .map(|c| Some(Tone::Dcs(c)))
            .map_err(|e| e.0);
    }
    Err("it is neither a CTCSS nor a DCS tone".to_string())
}

/// qdmr's squelch is 0-10; 1-10 become 10-100 %. The manual says 0 is open squelch; RadioFoundry
/// instead treats it like `!default` (the radio's own setting). `zero_is_open` picks which.
fn squelch(node: Option<&Node>, zero_is_open: bool) -> Result<Squelch, String> {
    match node {
        None | Some(Node::Default | Node::Null) => Ok(Squelch::Default),
        Some(node) => match node.as_int() {
            Some(0) if zero_is_open => Ok(Squelch::Percent(0)),
            Some(0) => Ok(Squelch::Default),
            Some(n @ 1..=10) => Ok(Squelch::Percent(n as u8 * 10)),
            _ => Err(format!(
                "\"{}\" is not a squelch level from 0 to 10",
                node.text()
            )),
        },
    }
}

fn dmr_number(node: Option<&Node>) -> Option<DmrNumber> {
    let value = u32::try_from(node?.as_int()?).ok()?;
    DmrNumber::new(value).ok()
}

/// The text of an optional scalar ("" when absent).
fn text_of<'a>(map: &'a Map, key: &str) -> &'a str {
    map.get(key).map(Node::text).unwrap_or_default()
}

/// A section's elements as a slice (empty if absent).
fn section<'a>(root: &'a Map, key: &str) -> &'a [Node] {
    root.get(key).map(Node::items).unwrap_or_default()
}

/// Nothing worth keeping: null, an empty list or map, or only such values.
fn is_blank(node: &Node) -> bool {
    match node {
        Node::Null => true,
        Node::Seq(items) => items.iter().all(is_blank),
        Node::Map(m) => m.entries.iter().all(|(_, v)| is_blank(v)),
        _ => false,
    }
}

// --- the reader ------------------------------------------------------------------------------

struct Reader<'a> {
    d: &'a Dialect,
    file: &'a str,
    diags: &'a mut Diagnostics,
}

/// qdmr ids (`ch1`, `cont3`) to model ids, per kind.
type IdMap = HashMap<String, Id>;

impl Reader<'_> {
    fn driver(&self) -> &'static str {
        self.d.info.id
    }

    fn at(&self, code: Code, who: &Who, message: String) -> Diagnostic {
        let d = Diagnostic::new(code, message).file(self.file);
        let d = if who.line > 0 {
            d.line(who.line as u64)
        } else {
            d
        };
        d.item(who.kind, who.id.as_str(), &who.name)
    }

    /// Reports a value that could not be understood and that `used` replaces.
    fn invalid(&mut self, who: &Who, field: &str, problem: &str, used: &str, help: &str) {
        let d = self
            .at(
                Code::InvalidValue,
                who,
                format!("{field}: {problem}; using {used}"),
            )
            .column(field)
            .help(help);
        self.diags.push(d);
    }

    /// Reports a reference to an element the file does not define; the reference is dropped.
    fn unresolved(&mut self, who: &Who, field: &str, value: &str, noun: &str) {
        let d = self
            .at(
                Code::UnresolvedReference,
                who,
                format!(
                    "{field} \"{value}\" is not the id of any {noun}; the reference was dropped"
                ),
            )
            .column(field)
            .help(format!("Add the {noun} to the file, or correct the id."));
        self.diags.push(d);
    }

    /// Reports an element that cannot be read at all.
    fn skip(&mut self, line: usize, what: &str, problem: &str, severity: Severity) {
        let mut d = Diagnostic::new(
            Code::RecordSkipped,
            format!("{what} was skipped: {problem}"),
        )
        .file(self.file);
        if line > 0 {
            d = d.line(line as u64);
        }
        d.severity = severity;
        self.diags.push(d);
    }

    /// An element with an unknown type word (`- foo: {...}`) is skipped.
    fn unknown_type(&mut self, section: &str, kind: &str, line: usize) {
        let d = Diagnostic::new(
            Code::UnsupportedFeature,
            format!("{section} entry of type \"{kind}\" is not supported and was skipped"),
        )
        .file(self.file)
        .line(line as u64);
        self.diags.push(d);
    }

    fn provenance(&self, who: &Who) -> Option<Provenance> {
        Some(Provenance {
            driver: self.driver().to_string(),
            file: self.file.to_string(),
            line: who.line as u64,
        })
    }

    /// Wraps this driver's extras in the model's shape.
    fn own_extras(&self, values: BTreeMap<String, String>) -> Extras {
        let mut extras = Extras::new();
        if !values.is_empty() {
            extras.insert(self.driver().to_string(), values);
        }
        extras
    }

    /// Records a qdmr id in `map`; a second element with the same id is reported, and
    /// references keep resolving to the first.
    fn register(&mut self, map: &mut IdMap, qdmr_id: &str, who: &Who) {
        if qdmr_id.is_empty() {
            return;
        }
        if map.contains_key(qdmr_id) {
            let d = self
                .at(
                    Code::AmbiguousName,
                    who,
                    format!("another element already has the id \"{qdmr_id}\"; references to it use the first one"),
                )
                .help("Ids must be unique in the file.");
            self.diags.push(d);
        } else {
            map.insert(qdmr_id.to_string(), who.id.clone());
        }
    }

    /// Resolves a reference node (`contact: cont3`) through `map`.
    fn resolve(
        &mut self,
        who: &Who,
        field: &str,
        node: Option<&Node>,
        map: &IdMap,
        noun: &str,
    ) -> Option<Id> {
        let value = match node {
            None | Some(Node::Null | Node::Default) => return None,
            Some(node) => node.text(),
        };
        if value.is_empty() {
            return None;
        }
        let found = map.get(value).cloned();
        if found.is_none() {
            self.unresolved(who, field, value, noun);
        }
        found
    }

    fn codeplug(&mut self, root: &Map) -> Codeplug {
        let mut cp = Codeplug {
            source: Some(self.driver().to_string()),
            ..Codeplug::default()
        };
        let mut kept: BTreeMap<String, String> = BTreeMap::new();

        let radio_ids = self.radio_ids(root, &mut cp);
        let contacts = self.contacts(root, &mut cp, &mut kept);
        let lists = self.group_lists(root, &contacts, &mut cp);
        let scan_lists = self.scan_list_ids(root, &mut cp);
        let channels = self.channels(root, &radio_ids, &contacts, &lists, &scan_lists, &mut cp);
        self.scan_list_members(root, &channels, &mut cp);
        self.zones(root, &channels, &mut cp);
        self.keep_sections(root, &mut kept);
        cp.extras = self.own_extras(kept);
        cp
    }

    fn radio_ids(&mut self, root: &Map, cp: &mut Codeplug) -> IdMap {
        let mut ids = IdAllocator::new();
        let mut map = IdMap::new();
        for node in section(root, "radioIDs") {
            let Some((kind, item, line)) = element(node) else {
                self.skip(
                    line_of(node),
                    "A radio ID",
                    "it is not an element like `- dmr: {...}`",
                    Severity::Warning,
                );
                continue;
            };
            if !matches!(kind, "dmr" | "digital") {
                self.unknown_type("radioIDs", kind, line);
                continue;
            }
            let name = text_of(item, "name").to_string();
            let Some(number) = dmr_number(item.get("number")) else {
                // qdmr writes 0 for "not set", which a DMR ID cannot be.
                self.skip(
                    line,
                    &format!("The radio ID \"{name}\""),
                    "its number is not a DMR ID from 1 to 16777215",
                    Severity::Warning,
                );
                continue;
            };
            let who = Who {
                kind: ItemKind::RadioId,
                line,
                id: ids.allocate(&name, "radio-id"),
                name: name.clone(),
            };
            self.register(&mut map, text_of(item, "id"), &who);
            cp.radio_ids.push(RadioId {
                id: who.id.clone(),
                name,
                number,
                provenance: self.provenance(&who),
                extras: Extras::new(),
            });
        }
        // The default ID (settings.defaultID) is the radio's own: the model keeps it first.
        let default = root
            .get("settings")
            .and_then(|s| s.get("defaultID"))
            .map(Node::text)
            .and_then(|id| map.get(id));
        if let Some(position) = default.and_then(|d| cp.radio_ids.iter().position(|r| &r.id == d)) {
            let first = cp.radio_ids.remove(position);
            cp.radio_ids.insert(0, first);
        }
        map
    }

    /// `openGD77` keys not in the model, kept when they differ from `defaults`.
    fn keep_opengd77(
        item: &Map,
        modeled: &[&str],
        defaults: &[(&str, &str)],
        values: &mut BTreeMap<String, String>,
    ) {
        let Some(block) = item.get("openGD77").and_then(Node::as_map) else {
            return;
        };
        for (key, value) in &block.entries {
            let text = value.flow();
            let is_default = defaults.iter().any(|(k, v)| k == key && *v == text);
            if !modeled.contains(&key.as_str()) && !is_default {
                values.insert(format!("openGD77.{key}"), text);
            }
        }
    }

    /// Keys of `item` that are not in `modeled`, kept verbatim.
    fn keep_other_keys(item: &Map, modeled: &[&[&str]], values: &mut BTreeMap<String, String>) {
        for (key, value) in &item.entries {
            let is_modeled = modeled.iter().any(|keys| keys.contains(&key.as_str()));
            // `openGD77` is kept per key; an unset `vox` is what the writer writes anyway.
            if is_modeled || key == "openGD77" || (key == "vox" && *value == Node::Default) {
                continue;
            }
            values.insert(key.clone(), value.flow());
        }
    }

    fn contacts(
        &mut self,
        root: &Map,
        cp: &mut Codeplug,
        kept: &mut BTreeMap<String, String>,
    ) -> IdMap {
        let mut ids = IdAllocator::new();
        let mut map = IdMap::new();
        let mut dtmf: Vec<Node> = Vec::new();
        for node in section(root, "contacts") {
            let Some((kind, item, line)) = element(node) else {
                self.skip(
                    line_of(node),
                    "A contact",
                    "it is not an element like `- dmr: {...}`",
                    Severity::Warning,
                );
                continue;
            };
            if kind == "dtmf" {
                // No model field: kept (without its id) so the same driver writes it back.
                let rest = item
                    .entries
                    .iter()
                    .filter(|(k, _)| k != "id")
                    .cloned()
                    .collect();
                dtmf.push(Node::Map(Map {
                    line,
                    entries: rest,
                }));
                continue;
            }
            if !matches!(kind, "dmr" | "digital") {
                self.unknown_type("contacts", kind, line);
                continue;
            }
            let name = text_of(item, "name").to_string();
            let call_type = match item.get("type").map(Node::text) {
                None | Some("GroupCall") => Some(CallType::Group),
                Some("PrivateCall") => Some(CallType::Private),
                Some("AllCall") => Some(CallType::AllCall),
                Some(_) => None,
            };
            let number = dmr_number(item.get("number"))
                .or((call_type == Some(CallType::AllCall)).then_some(DmrNumber::ALL_CALL));
            let Some(number) = number else {
                self.skip(
                    line,
                    &format!("The contact \"{name}\""),
                    "its number is not a DMR ID from 1 to 16777215",
                    Severity::Error,
                );
                continue;
            };
            let who = Who {
                kind: ItemKind::Talkgroup,
                line,
                id: ids.allocate(&name, "tg"),
                name: name.clone(),
            };
            let call_type = call_type.unwrap_or_else(|| {
                self.invalid(
                    &who,
                    "type",
                    &format!("\"{}\" is not a call type", text_of(item, "type")),
                    "GroupCall",
                    "The type is GroupCall, PrivateCall or AllCall.",
                );
                CallType::Group
            });
            self.register(&mut map, text_of(item, "id"), &who);
            let mut values = BTreeMap::new();
            Self::keep_opengd77(item, &[], &CONTACT_OPENGD77_DEFAULTS, &mut values);
            Self::keep_other_keys(
                item,
                &[&["id", "name", "type", "number", "ring"]],
                &mut values,
            );
            cp.talkgroups.push(Talkgroup {
                id: who.id.clone(),
                name,
                number,
                call_type,
                alert: item.get("ring").and_then(Node::as_bool).unwrap_or(false),
                provenance: self.provenance(&who),
                extras: self.own_extras(values),
            });
        }
        if !dtmf.is_empty() {
            kept.insert("contacts.dtmf".to_string(), Node::Seq(dtmf).flow());
        }
        map
    }

    fn group_lists(&mut self, root: &Map, contacts: &IdMap, cp: &mut Codeplug) -> IdMap {
        let mut ids = IdAllocator::new();
        let mut map = IdMap::new();
        for node in section(root, "groupLists") {
            let Some(item) = node.as_map() else {
                self.skip(
                    line_of(node),
                    "A group list",
                    "it is not a mapping",
                    Severity::Warning,
                );
                continue;
            };
            let name = text_of(item, "name").to_string();
            let who = Who {
                kind: ItemKind::TalkgroupList,
                line: item.line,
                id: ids.allocate(&name, "list"),
                name: name.clone(),
            };
            self.register(&mut map, text_of(item, "id"), &who);
            let talkgroups = item
                .get("contacts")
                .map(Node::items)
                .unwrap_or_default()
                .iter()
                .filter_map(|r| self.resolve(&who, "contacts", Some(r), contacts, "contact"))
                .collect();
            cp.talkgroup_lists.push(TalkgroupList {
                id: who.id.clone(),
                name,
                talkgroups,
                provenance: self.provenance(&who),
                extras: Extras::new(),
            });
        }
        map
    }

    /// Scan lists are created first, empty, so channels can refer to them; their members are
    /// filled in once the channels exist ([`Self::scan_list_members`]).
    fn scan_list_ids(&mut self, root: &Map, cp: &mut Codeplug) -> IdMap {
        let mut ids = IdAllocator::new();
        let mut map = IdMap::new();
        for node in section(root, "scanLists") {
            let Some(item) = node.as_map() else {
                self.skip(
                    line_of(node),
                    "A scan list",
                    "it is not a mapping",
                    Severity::Warning,
                );
                continue;
            };
            let name = text_of(item, "name").to_string();
            let who = Who {
                kind: ItemKind::ScanList,
                line: item.line,
                id: ids.allocate(&name, "scan"),
                name: name.clone(),
            };
            self.register(&mut map, text_of(item, "id"), &who);
            let mut values = BTreeMap::new();
            Self::keep_other_keys(item, &[&["id", "name", "channels"]], &mut values);
            cp.scan_lists.push(ScanList {
                id: who.id.clone(),
                name,
                channels: Vec::new(),
                provenance: self.provenance(&who),
                extras: self.own_extras(values),
            });
        }
        map
    }

    fn scan_list_members(&mut self, root: &Map, channels: &IdMap, cp: &mut Codeplug) {
        // `scan_lists` holds one entry per readable element, in file order, like the section.
        let items = section(root, "scanLists").iter().filter_map(Node::as_map);
        for (item, list) in items.zip(cp.scan_lists.iter_mut()) {
            let who = Who {
                kind: ItemKind::ScanList,
                line: item.line,
                id: list.id.clone(),
                name: list.name.clone(),
            };
            list.channels = item
                .get("channels")
                .map(Node::items)
                .unwrap_or_default()
                .iter()
                .filter_map(|r| self.resolve(&who, "channels", Some(r), channels, "channel"))
                .collect();
        }
    }

    fn channels(
        &mut self,
        root: &Map,
        radio_ids: &IdMap,
        contacts: &IdMap,
        lists: &IdMap,
        scan_lists: &IdMap,
        cp: &mut Codeplug,
    ) -> IdMap {
        let mut ids = IdAllocator::new();
        let mut map = IdMap::new();
        let default_radio_id = cp.radio_ids.first().map(|r| r.id.clone());
        for node in section(root, "channels") {
            let Some((kind, item, line)) = element(node) else {
                self.skip(
                    line_of(node),
                    "A channel",
                    "it is not an element like `- fm: {...}`",
                    Severity::Warning,
                );
                continue;
            };
            let kind = match kind {
                "dmr" | "digital" => ModeKind::Dmr,
                "fm" | "analog" => ModeKind::Fm,
                "am" if self.d.am_channels => ModeKind::Am,
                other => {
                    self.unknown_type("channels", other, line);
                    continue;
                }
            };
            let name = text_of(item, "name").to_string();
            let rx = item.get("rxFrequency").map(frequency);
            let Some(Ok(rx_frequency)) = rx else {
                let problem = match rx {
                    Some(Err(e)) => format!("receive frequency: {e}"),
                    _ => "it has no receive frequency".to_string(),
                };
                self.skip(
                    line,
                    &format!("The channel \"{name}\""),
                    &problem,
                    Severity::Error,
                );
                continue;
            };
            let who = Who {
                kind: ItemKind::Channel,
                line,
                id: ids.allocate(&name, "ch"),
                name: name.clone(),
            };
            let qdmr_id = text_of(item, "id");
            self.register(&mut map, qdmr_id, &who);

            let mut rx_only = match item.get("rxOnly") {
                None | Some(Node::Default | Node::Null) => false,
                Some(node) => node.as_bool().unwrap_or_else(|| {
                    // Not transmitting is the safe reading of an unreadable flag.
                    self.invalid(
                        &who,
                        "rxOnly",
                        "it is not true or false",
                        "true (receive only, to be safe)",
                        "rxOnly is true or false.",
                    );
                    true
                }),
            };
            let tx_frequency = match item.get("txFrequency").map(frequency) {
                None => rx_frequency,
                // qdmr writes `txFrequency: ~` for receive-only channels (AM ones at least); a
                // channel that may transmit must not guess a frequency.
                Some(Err(_)) if item.get("txFrequency") == Some(&Node::Null) && rx_only => {
                    rx_frequency
                }
                Some(Ok(f)) => f,
                Some(Err(e)) => {
                    self.invalid(
                        &who,
                        "txFrequency",
                        &e,
                        "the receive frequency, receive only",
                        "Correct the transmit frequency.",
                    );
                    rx_only = true;
                    rx_frequency
                }
            };
            let tx_timeout = match item.get("timeout").map(timeout).transpose() {
                Ok(t) => t.unwrap_or_default(),
                Err(e) => {
                    self.invalid(
                        &who,
                        "timeout",
                        &e,
                        "the radio's default",
                        "Use a duration like 60 s or 3 min.",
                    );
                    Timeout::Default
                }
            };
            let tx_permit = match item.get("admit") {
                None | Some(Node::Default | Node::Null) => TxPermit::Always,
                Some(node) => match node.text() {
                    "Always" => TxPermit::Always,
                    "Free" => TxPermit::ChannelFree,
                    "Tone" => TxPermit::DifferentTone,
                    "ColorCode" => TxPermit::SameColorCode,
                    other => {
                        // Waiting for a free channel is the restrictive choice.
                        self.invalid(
                            &who,
                            "admit",
                            &format!("\"{other}\" is not an admit criterion"),
                            "Free (transmit only on a free channel)",
                            "admit is Always, Free, Tone or ColorCode.",
                        );
                        TxPermit::ChannelFree
                    }
                },
            };
            let mut values = BTreeMap::new();
            if !qdmr_id.is_empty() {
                values.insert("id".to_string(), yaml::quote(qdmr_id));
            }
            match item.get("power") {
                None | Some(Node::Default | Node::Null) => {}
                Some(node) => match POWER_LEVELS
                    .iter()
                    .find(|l| l.eq_ignore_ascii_case(node.text()))
                {
                    // No wattage is known for a level name, so the model keeps "default" and the
                    // name is kept for writing back.
                    Some(level) => {
                        values.insert("power".to_string(), (*level).to_string());
                    }
                    None => self.invalid(
                        &who,
                        "power",
                        &format!("\"{}\" is not a power level", node.text()),
                        "the radio's default",
                        "Power is Min, Low, Mid, High or Max.",
                    ),
                },
            }
            let scan_key = item.get("scanList").or_else(|| item.get("scanListRef"));
            let scan_list = self.resolve(&who, "scanList", scan_key, scan_lists, "scan list");
            let block = item.get("openGD77").and_then(Node::as_map);
            let skip = |key: &str| {
                block
                    .and_then(|b| b.get(key))
                    .and_then(Node::as_bool)
                    .unwrap_or(false)
            };
            let scan = ChannelScan {
                skip_zone: skip("scanZoneSkip"),
                skip_all: skip("scanAllSkip"),
                scan_list,
            };
            Self::keep_opengd77(item, &SCAN_SKIP_KEYS, &OPENGD77_DEFAULTS, &mut values);

            let mode = if kind == ModeKind::Dmr {
                let radio_id = self
                    .resolve(
                        &who,
                        "radioId",
                        item.get("radioId").or_else(|| item.get("radioID")),
                        radio_ids,
                        "radio ID",
                    )
                    .filter(|id| Some(id) != default_radio_id.as_ref());
                let color_code = match item.get("colorCode") {
                    None => ColorCode::new(1).unwrap_or_default(),
                    Some(node) => node
                        .as_int()
                        .and_then(|n| u8::try_from(n).ok())
                        .and_then(|n| ColorCode::new(n).ok())
                        .unwrap_or_else(|| {
                            self.invalid(
                                &who,
                                "colorCode",
                                &format!("\"{}\" is not a color code from 0 to 15", node.text()),
                                "1",
                                "Color codes are 0 to 15.",
                            );
                            ColorCode::new(1).unwrap_or_default()
                        }),
                };
                let timeslot = match item.get("timeSlot").map(Node::text) {
                    None | Some("TS1") => Timeslot::One,
                    Some("TS2") => Timeslot::Two,
                    Some(other) => {
                        self.invalid(
                            &who,
                            "timeSlot",
                            &format!("\"{other}\" is not TS1 or TS2"),
                            "TS1",
                            "The time slot is TS1 or TS2.",
                        );
                        Timeslot::One
                    }
                };
                Self::keep_other_keys(
                    item,
                    &[&COMMON_CHANNEL_KEYS, &DMR_CHANNEL_KEYS],
                    &mut values,
                );
                Mode::Dmr(DmrSettings {
                    timeslot,
                    color_code,
                    talkgroup: self.resolve(
                        &who,
                        "contact",
                        item.get("contact"),
                        contacts,
                        "contact",
                    ),
                    talkgroup_list: self.resolve(
                        &who,
                        "groupList",
                        item.get("groupList"),
                        lists,
                        "group list",
                    ),
                    radio_id,
                })
            } else if kind == ModeKind::Fm {
                let bandwidth = match item.get("bandwidth").map(Node::text) {
                    None | Some("Narrow") => FmSettings::NARROW,
                    Some("Wide") => FmSettings::WIDE,
                    Some(other) => {
                        self.invalid(
                            &who,
                            "bandwidth",
                            &format!("\"{other}\" is not Narrow or Wide"),
                            "Narrow",
                            "The bandwidth is Narrow (12.5 kHz) or Wide (25 kHz).",
                        );
                        FmSettings::NARROW
                    }
                };
                let tone_of = |key: &str, reader: &mut Self| {
                    tone(item.get(key)).unwrap_or_else(|e| {
                        reader.invalid(
                            &who,
                            key,
                            &e,
                            "no tone",
                            "Tones are {ctcss: 67 Hz} or {dcs: 23}.",
                        );
                        None
                    })
                };
                let rx_tone = tone_of("rxTone", self);
                let tx_tone = tone_of("txTone", self);
                let squelch = self.channel_squelch(&who, item);
                Self::keep_other_keys(item, &[&COMMON_CHANNEL_KEYS, &FM_CHANNEL_KEYS], &mut values);
                Mode::Fm(FmSettings {
                    bandwidth,
                    squelch,
                    rx_tone,
                    tx_tone,
                })
            } else {
                // AM channels have no bandwidth or tones in the model.
                let squelch = self.channel_squelch(&who, item);
                Self::keep_other_keys(item, &[&COMMON_CHANNEL_KEYS, &AM_CHANNEL_KEYS], &mut values);
                Mode::Am(AmSettings { squelch })
            };
            self.report_channel_kind(&who, item, kind, rx_only);
            cp.channels.push(Channel {
                id: who.id.clone(),
                name,
                rx_frequency,
                tx_frequency,
                rx_only,
                power: Power::Default,
                tx_timeout,
                tx_permit,
                scan,
                mode,
                provenance: self.provenance(&who),
                extras: self.own_extras(values),
            });
        }
        map
    }

    /// Warns about a channel of one of RadioFoundry's kinds (its `radioFoundry` block names a
    /// `mode`). plungle has no model for these modes yet, so the channel reads as the plain FM or
    /// DMR channel the record holds. The block is kept, so writing this format again restores the
    /// kind, but another format gets an ordinary channel: in a different mode, and transmitting
    /// even where RadioFoundry would not (`transmit: false`).
    fn report_channel_kind(&mut self, who: &Who, item: &Map, kind: ModeKind, rx_only: bool) {
        let Some(block) = item.get("radioFoundry").and_then(Node::as_map) else {
            return;
        };
        let mode = match block.get("mode").map(Node::text) {
            None | Some("") => return,
            Some("T3") => "DMR Tier III trunked",
            Some("P25") => "P25",
            Some("P25T") => "P25 trunked",
            Some("NXDN") => "NXDN",
            Some("AES") => "DMR AES (encrypted)",
            Some("YSF") => "YSF (System Fusion)",
            Some(other) => other,
        };
        let mut message = format!(
            "The channel \"{}\" uses {mode}, which plungle cannot convert yet; it is read as a plain {kind} channel. Written back for {} it keeps its mode, but other formats get an ordinary {kind} channel",
            who.name, self.d.program
        );
        let no_tx = block.get("transmit").and_then(Node::as_bool) == Some(false);
        if no_tx && !rx_only {
            message.push_str(
                " that transmits, although RadioFoundry does not transmit on it (transmit: false)",
            );
        }
        let d = self
            .at(Code::UnsupportedFeature, who, message)
            .column("radioFoundry.mode")
            .help("Before converting to another format, delete this channel or set it to receive only, and check its frequencies and contact.");
        self.diags.push(d);
    }

    /// A channel's `squelch`; an unreadable value becomes the radio's default.
    fn channel_squelch(&mut self, who: &Who, item: &Map) -> Squelch {
        squelch(item.get("squelch"), self.d.squelch_zero_is_open).unwrap_or_else(|e| {
            self.invalid(
                who,
                "squelch",
                &e,
                "the radio's default",
                "Squelch is 0 to 10 or !default.",
            );
            Squelch::Default
        })
    }

    /// qdmr zones have two lists, A and B; the model's have one. A zone with channels in both
    /// becomes two zones, "<name> A" and "<name> B" (as RadioFoundry and dmrconf do); a zone
    /// with channels in only one list becomes one zone with the zone's name.
    fn zones(&mut self, root: &Map, channels: &IdMap, cp: &mut Codeplug) {
        let mut ids = IdAllocator::new();
        for node in section(root, "zones") {
            let Some(item) = node.as_map() else {
                self.skip(
                    line_of(node),
                    "A zone",
                    "it is not a mapping",
                    Severity::Warning,
                );
                continue;
            };
            let name = text_of(item, "name").to_string();
            let members = |reader: &mut Self, key: &str, who: &Who| -> Vec<Id> {
                item.get(key)
                    .map(Node::items)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|r| reader.resolve(who, key, Some(r), channels, "channel"))
                    .collect()
            };
            let who = Who {
                kind: ItemKind::Zone,
                line: item.line,
                id: Id::new(""),
                name: name.clone(),
            };
            let a = members(self, "A", &who);
            let b = members(self, "B", &who);
            let parts = match (a.is_empty(), b.is_empty()) {
                (_, true) => vec![(name, a)],
                (true, false) => vec![(name, b)],
                (false, false) => vec![(format!("{name} A"), a), (format!("{name} B"), b)],
            };
            for (name, channels) in parts {
                let id = ids.allocate(&name, "zone");
                let who = Who {
                    id: id.clone(),
                    name: name.clone(),
                    ..who.clone()
                };
                cp.zones.push(Zone {
                    id,
                    name,
                    channels,
                    provenance: self.provenance(&who),
                    extras: Extras::new(),
                });
            }
        }
    }

    /// Keeps the sections plungle does not convert and tells the user once.
    fn keep_sections(&mut self, root: &Map, kept: &mut BTreeMap<String, String>) {
        let mut names: Vec<String> = Vec::new();
        for (key, value) in &root.entries {
            if key == "version" {
                if !value.text().is_empty() {
                    kept.insert("version".to_string(), value.text().to_string());
                }
            } else if key == "settings" {
                let mut any = false;
                for (k, v) in value
                    .as_map()
                    .map(|m| m.entries.as_slice())
                    .unwrap_or_default()
                {
                    if k != "defaultID" && !is_blank(v) {
                        kept.insert(format!("settings.{k}"), v.flow());
                        any = true;
                    }
                }
                if any {
                    names.push("settings".to_string());
                }
            } else if !MODELED_SECTIONS.contains(&key.as_str()) && !is_blank(value) {
                kept.insert(key.clone(), value.flow());
                names.push(key.clone());
            }
        }
        if kept.contains_key("contacts.dtmf") {
            names.push("DTMF contacts".to_string());
        }
        if !names.is_empty() {
            let mut d = Diagnostic::new(
                Code::UnsupportedFeature,
                format!(
                    "The file has data plungle does not convert ({}); it is kept when the codeplug is written as {} again, and left out of other formats",
                    names.join(", "),
                    self.d.info.name
                ),
            )
            .file(self.file)
            .help("Other formats have no place for it; check those settings in the program you write the result with.");
            d.severity = Severity::Info;
            self.diags.push(d);
        }
    }
}

fn line_of(node: &Node) -> usize {
    node.as_map().map_or(0, |m| m.line)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(text: &str) -> Node {
        Node::Plain(text.to_string())
    }

    #[test]
    fn frequencies_in_every_unit_and_qdmr_float_noise() {
        for (text, hz) in [
            ("439.5625 MHz", 439_562_500),
            ("439.5625", 439_562_500),
            ("145500 kHz", 145_500_000),
            ("146520000 Hz", 146_520_000),
            ("0.4395625 GHz", 439_562_500),
            ("146.52000000000001", 146_520_000),
            ("144.51499999999999", 144_515_000),
            ("446", 446_000_000),
            ("446 mhz", 446_000_000),
        ] {
            assert_eq!(frequency(&plain(text)).map(Frequency::hz), Ok(hz), "{text}");
        }
        for bad in [
            "",
            "0",
            "-1 MHz",
            "abc",
            "1e6",
            "146.52 parsecs",
            "1.2.3",
            "99999999999 MHz",
        ] {
            assert!(frequency(&plain(bad)).is_err(), "{bad:?}");
        }
        assert!(frequency(&Node::Null).is_err());
    }

    #[test]
    fn durations() {
        for (text, expected) in [
            ("3 min", Timeout::Seconds(180)),
            ("45 s", Timeout::Seconds(45)),
            ("45", Timeout::Seconds(45)),
            ("1.5 min", Timeout::Seconds(90)),
            ("500 ms", Timeout::Seconds(1)),
            ("1 h", Timeout::Seconds(3600)),
            ("infinite", Timeout::Off),
            ("off", Timeout::Off),
            ("0", Timeout::Off),
        ] {
            assert_eq!(timeout(&plain(text)), Ok(expected), "{text}");
        }
        assert_eq!(timeout(&Node::Default), Ok(Timeout::Default));
        assert!(timeout(&plain("soon")).is_err() && timeout(&plain("3 fortnights")).is_err());
    }

    #[test]
    fn tones() {
        let parse = |source: &str| tone(yaml::parse(source).unwrap().get("t"));
        let ctcss = |dhz| Some(Tone::Ctcss(CtcssTone::from_decihertz(dhz).unwrap()));
        assert_eq!(parse("t: {ctcss: 67}"), Ok(ctcss(670)));
        assert_eq!(parse("t: {ctcss: 67 Hz}"), Ok(ctcss(670)));
        assert_eq!(parse("t: {ctcss: 250.300003}"), Ok(ctcss(2503)));
        assert_eq!(parse("t: ~"), Ok(None));
        let dcs = |text: &str| Some(Tone::Dcs(DcsCode::parse(text).unwrap()));
        assert_eq!(parse("t: {dcs: 23}"), Ok(dcs("D023N")));
        assert_eq!(parse("t: {dcs: -754}"), Ok(dcs("D754I")));
        assert_eq!(parse("t: {dcs: i037}"), Ok(dcs("D037I")));
        assert_eq!(tone(None), Ok(None));
        for bad in [
            "t: {ctcss: 5}",
            "t: {ctcss: 67 kHz}",
            "t: {dcs: 89}",
            "t: {dcs: 1234}",
            "t: {foo: 1}",
            "t: 67",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn squelch_levels() {
        // RadioFoundry reads 0 as "default", qdmr as "open".
        assert_eq!(squelch(Some(&plain("5")), false), Ok(Squelch::Percent(50)));
        assert_eq!(
            squelch(Some(&plain("10")), false),
            Ok(Squelch::Percent(100))
        );
        assert_eq!(squelch(Some(&plain("0")), false), Ok(Squelch::Default));
        assert_eq!(squelch(Some(&plain("0")), true), Ok(Squelch::Percent(0)));
        assert_eq!(squelch(Some(&plain("5")), true), Ok(Squelch::Percent(50)));
        assert_eq!(squelch(Some(&Node::Default), true), Ok(Squelch::Default));
        assert_eq!(squelch(None, false), Ok(Squelch::Default));
        for bad in ["11", "-1"] {
            assert!(
                squelch(Some(&plain(bad)), true).is_err()
                    && squelch(Some(&plain(bad)), false).is_err()
            );
        }
    }
}
