//! plungle JSON: reading and writing the shared format.

use std::collections::HashSet;

use crate::diagnostics::{Code, Diagnostic, Diagnostics, Fatal, ItemKind, Severity};
use crate::model::{Codeplug, FORMAT_VERSION, Id};
use crate::text::{self, TextEncoding};

/// Whether `bytes` look like a plungle JSON codeplug (a JSON object with `plungle_format`).
/// A byte-order mark (UTF-8 or UTF-16, as Windows editors write) is allowed.
pub fn looks_like_plungle_json(bytes: &[u8]) -> bool {
    // `decode` sniffs and strips a BOM, falling back to UTF-8.
    let (text, _, _) = encoding_rs::UTF_8.decode(bytes);
    text.trim_start().starts_with('{') && text.contains("\"plungle_format\"")
}

/// Reads a plungle JSON codeplug, checking the schema version, unknown fields, and that ids are
/// unique.
pub fn read(file: &str, bytes: &[u8], diags: &mut Diagnostics) -> Result<Codeplug, Fatal> {
    // Hand-edited files may have a BOM or be saved as UTF-16 (Windows Notepad does both).
    // The "encoding detected" notice is not interesting for plungle's own files, so only
    // warnings from decoding are kept.
    let mut decoding = Diagnostics::new();
    let decoded = text::decode(file, bytes, TextEncoding::UTF_8, None, &mut decoding)?;
    for d in decoding {
        if d.severity > Severity::Info {
            diags.push(d);
        }
    }
    let value: serde_json::Value = serde_json::from_str(&decoded.text).map_err(|e| {
        Diagnostic::new(Code::JsonInvalid, format!("not valid JSON: {e}"))
            .file(file)
            .line(e.line() as u64)
            .help("Check the file was saved completely, or export it again from plungle.")
    })?;
    let version = value
        .get("plungle_format")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| {
            Diagnostic::new(
                Code::JsonInvalid,
                "this JSON file is not a plungle codeplug (no \"plungle_format\" version)",
            )
            .file(file)
        })?;
    if version > u64::from(FORMAT_VERSION) {
        return Err(Diagnostic::new(
            Code::FormatTooNew,
            format!(
                "written by a newer plungle (format {version}; this version reads up to {FORMAT_VERSION})"
            ),
        )
        .file(file)
        .help("Use the latest version of plungle.")
        .into());
    }
    check_unknown_fields(file, &value, diags);
    // Migrations from older versions go here (none yet: version 1 is the first).
    let codeplug: Codeplug = serde_json::from_value(value).map_err(|e| {
        Diagnostic::new(
            Code::JsonInvalid,
            format!("not a valid plungle codeplug: {e}"),
        )
        .file(file)
        .help("If you edited the file by hand, check the field named in the message.")
    })?;
    check_unique_ids(file, &codeplug, diags);
    Ok(codeplug)
}

/// Writes a codeplug as pretty-printed plungle JSON (UTF-8, no BOM, trailing newline).
pub fn write(codeplug: &Codeplug) -> Result<Vec<u8>, Fatal> {
    let mut out = serde_json::to_vec_pretty(codeplug).map_err(|e| {
        Diagnostic::new(Code::Internal, format!("could not serialize codeplug: {e}"))
    })?;
    out.push(b'\n');
    Ok(out)
}

// Field names the model knows, per object kind. serde silently ignores unknown fields, so a
// typo in a hand-edited file ("rx_onyl": true) would otherwise be lost without a word; that
// could make an RX-only channel transmit. Keep these lists in sync with `model.rs` (the
// `known_fields_match_model` test checks the common case).
const CODEPLUG_FIELDS: &[&str] = &[
    "plungle_format",
    "source",
    "channels",
    "zones",
    "scan_lists",
    "talkgroups",
    "talkgroup_lists",
    "radio_ids",
    "extras",
];
const CHANNEL_FIELDS: &[&str] = &[
    "id",
    "name",
    "rx_frequency",
    "tx_frequency",
    "rx_only",
    "power",
    "tx_timeout",
    "tx_permit",
    "scan",
    "mode",
    "provenance",
    "extras",
];
const FM_FIELDS: &[&str] = &["bandwidth", "squelch", "rx_tone", "tx_tone"];
const AM_FIELDS: &[&str] = &["squelch"];
const DMR_FIELDS: &[&str] = &[
    "timeslot",
    "color_code",
    "talkgroup",
    "talkgroup_list",
    "radio_id",
];
const SCAN_FIELDS: &[&str] = &["skip_zone", "skip_all", "scan_list"];
const LIST_FIELDS: &[&str] = &["id", "name", "channels", "provenance", "extras"];
const TALKGROUP_FIELDS: &[&str] = &[
    "id",
    "name",
    "number",
    "call_type",
    "alert",
    "provenance",
    "extras",
];
const TALKGROUP_LIST_FIELDS: &[&str] = &["id", "name", "talkgroups", "provenance", "extras"];
const RADIO_ID_FIELDS: &[&str] = &["id", "name", "number", "provenance", "extras"];

/// Reports every field name the model doesn't know (S0006). The field is ignored, so the error
/// tells the user their edit had no effect.
fn check_unknown_fields(file: &str, root: &serde_json::Value, diags: &mut Diagnostics) {
    let mut report = |what: String, item: Option<(ItemKind, &serde_json::Value)>, key: &str| {
        let mut d = Diagnostic::new(
            Code::UnknownField,
            format!("{what} has an unknown field \"{key}\", which was ignored"),
        )
        .file(file)
        .field(key)
        .help("Check the spelling against docs/format.md. Fields that belong to another mode (e.g. \"timeslot\" on an FM channel) are also ignored.");
        if let Some((kind, obj)) = item {
            let get = |k: &str| obj.get(k).and_then(serde_json::Value::as_str).unwrap_or("");
            d = d.item(kind, get("id"), get("name"));
        }
        diags.push(d);
    };
    let Some(root_obj) = root.as_object() else {
        return;
    };
    for key in root_obj.keys() {
        if !CODEPLUG_FIELDS.contains(&key.as_str()) {
            report("the codeplug".to_string(), None, key);
        }
    }
    // Checks every object in the array `section` against `known` (+ `extra_known(obj)`).
    let mut check_section =
        |section: &str,
         kind: ItemKind,
         known: &[&str],
         extra_known: &dyn Fn(&serde_json::Value) -> &'static [&'static str]| {
            let Some(items) = root.get(section).and_then(serde_json::Value::as_array) else {
                return;
            };
            for item in items {
                let Some(obj) = item.as_object() else {
                    continue;
                };
                let extra = extra_known(item);
                for key in obj.keys() {
                    if !known.contains(&key.as_str()) && !extra.contains(&key.as_str()) {
                        report(format!("a {}", kind.noun()), Some((kind, item)), key);
                    }
                }
                if kind == ItemKind::Channel
                    && let Some(scan) = obj.get("scan").and_then(serde_json::Value::as_object)
                {
                    for key in scan.keys() {
                        if !SCAN_FIELDS.contains(&key.as_str()) {
                            report(
                                format!("a {}", kind.noun()),
                                Some((kind, item)),
                                &format!("scan.{key}"),
                            );
                        }
                    }
                }
            }
        };
    let mode_fields = |item: &serde_json::Value| -> &'static [&'static str] {
        match item.get("mode").and_then(serde_json::Value::as_str) {
            Some("fm") => FM_FIELDS,
            Some("am") => AM_FIELDS,
            Some("dmr") => DMR_FIELDS,
            _ => &[],
        }
    };
    let none = |_: &serde_json::Value| -> &'static [&'static str] { &[] };
    check_section("channels", ItemKind::Channel, CHANNEL_FIELDS, &mode_fields);
    check_section("zones", ItemKind::Zone, LIST_FIELDS, &none);
    check_section("scan_lists", ItemKind::ScanList, LIST_FIELDS, &none);
    check_section("talkgroups", ItemKind::Talkgroup, TALKGROUP_FIELDS, &none);
    check_section(
        "talkgroup_lists",
        ItemKind::TalkgroupList,
        TALKGROUP_LIST_FIELDS,
        &none,
    );
    check_section("radio_ids", ItemKind::RadioId, RADIO_ID_FIELDS, &none);
}

fn check_unique_ids(file: &str, codeplug: &Codeplug, diags: &mut Diagnostics) {
    fn check<'a>(
        file: &str,
        kind: ItemKind,
        items: impl Iterator<Item = (&'a Id, &'a str)>,
        diags: &mut Diagnostics,
    ) {
        let mut seen = HashSet::new();
        for (id, name) in items {
            if !seen.insert(id) {
                diags.push(
                    Diagnostic::new(
                        Code::DuplicateId,
                        format!("more than one {} has the id \"{id}\"", kind.noun()),
                    )
                    .file(file)
                    .item(kind, id.as_str(), name)
                    .help("Give each item a different \"id\"; references use ids."),
                );
            }
        }
    }
    check(
        file,
        ItemKind::Channel,
        codeplug.channels.iter().map(|i| (&i.id, i.name.as_str())),
        diags,
    );
    check(
        file,
        ItemKind::Zone,
        codeplug.zones.iter().map(|i| (&i.id, i.name.as_str())),
        diags,
    );
    check(
        file,
        ItemKind::ScanList,
        codeplug.scan_lists.iter().map(|i| (&i.id, i.name.as_str())),
        diags,
    );
    check(
        file,
        ItemKind::Talkgroup,
        codeplug.talkgroups.iter().map(|i| (&i.id, i.name.as_str())),
        diags,
    );
    check(
        file,
        ItemKind::TalkgroupList,
        codeplug
            .talkgroup_lists
            .iter()
            .map(|i| (&i.id, i.name.as_str())),
        diags,
    );
    check(
        file,
        ItemKind::RadioId,
        codeplug.radio_ids.iter().map(|i| (&i.id, i.name.as_str())),
        diags,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_empty() {
        let cp = Codeplug::default();
        let bytes = write(&cp).unwrap();
        assert!(looks_like_plungle_json(&bytes));
        let mut d = Diagnostics::new();
        assert_eq!(read("x.json", &bytes, &mut d).unwrap(), cp);
        assert!(d.is_empty());
    }

    #[test]
    fn rejects_newer_and_garbage() {
        let mut d = Diagnostics::new();
        let err = read("x.json", br#"{"plungle_format": 999}"#, &mut d).unwrap_err();
        assert_eq!(err.0.code, Code::FormatTooNew);
        let err = read("x.json", b"{not json", &mut d).unwrap_err();
        assert_eq!(err.0.code, Code::JsonInvalid);
        let err = read("x.json", br#"{"channels": []}"#, &mut d).unwrap_err();
        assert_eq!(err.0.code, Code::JsonInvalid);
    }

    #[test]
    fn reports_unknown_fields_and_accepts_bom() {
        let json =
            "\u{FEFF}{\"plungle_format\":1,\"colour\":1,\"channels\":[{\"id\":\"a\",\"name\":\"A\",
            \"rx_frequency\":146520000,\"tx_frequency\":146520000,\"rx_onyl\":true,
            \"mode\":\"fm\",\"bandwidth\":25000,\"timeslot\":1,\"scan\":{\"skip\":true}}]}";
        assert!(looks_like_plungle_json(json.as_bytes()));
        let mut d = Diagnostics::new();
        let cp = read("x.json", json.as_bytes(), &mut d).unwrap();
        assert!(!cp.channels[0].rx_only);
        let unknown: Vec<_> = d
            .iter()
            .filter(|x| x.code == Code::UnknownField)
            .map(|x| x.location.field.clone().unwrap())
            .collect();
        assert_eq!(unknown, ["colour", "rx_onyl", "timeslot", "scan.skip"]);
        assert!(d.has_errors());
    }

    #[test]
    fn known_fields_match_model() {
        // Every field the model writes must be in the known lists (catches lists falling behind).
        let json = br#"{"plungle_format":1,"channels":[{"id":"a","name":"A",
            "rx_frequency":1,"tx_frequency":1,"rx_only":true,"mode":"dmr","timeslot":2,
            "color_code":1,"talkgroup":"t","talkgroup_list":"l","radio_id":"r",
            "scan":{"skip_zone":true,"skip_all":true,"scan_list":"s"},
            "provenance":{"driver":"d","file":"f","line":1},"extras":{"d":{"k":"v"}}}],
            "talkgroups":[{"id":"t","name":"T","number":1,"alert":true}]}"#;
        let mut d = Diagnostics::new();
        let cp = read("x.json", json, &mut d).unwrap();
        let mut again = Diagnostics::new();
        read("x.json", &write(&cp).unwrap(), &mut again).unwrap();
        assert!(
            again.iter().all(|x| x.code != Code::UnknownField),
            "{again:?}"
        );
    }

    #[test]
    fn reads_utf16_json() {
        let text = "{\"plungle_format\": 1}";
        let mut bytes = vec![0xFF, 0xFE];
        for u in text.encode_utf16() {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        assert!(looks_like_plungle_json(&bytes));
        let mut d = Diagnostics::new();
        assert_eq!(read("x.json", &bytes, &mut d).unwrap(), Codeplug::default());
    }

    #[test]
    fn reports_duplicate_ids() {
        let json = br#"{"plungle_format":1,"zones":[
            {"id":"a","name":"A","channels":[]},{"id":"a","name":"B","channels":[]}]}"#;
        let mut d = Diagnostics::new();
        read("x.json", json, &mut d).unwrap();
        assert_eq!(d.iter().filter(|x| x.code == Code::DuplicateId).count(), 1);
    }
}
