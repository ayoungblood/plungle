//! WebAssembly bindings for the plungle web front-end.
//!
//! This crate only translates between JavaScript and `plungle-core`: bytes and JSON strings in,
//! JSON strings and bytes out. It contains no conversion logic. User errors never throw; they
//! come back as diagnostics inside the JSON. (A bug in plungle can still trap, which the web
//! page handles by restarting the worker.)
//!
//! Functions return JSON as a `String` instead of JS objects so the bindings need no extra
//! dependencies; the TypeScript side parses it (see `web/src/types.ts` and
//! `web/src/editor-types.ts` for the shapes).
//!
//! The codeplug lives in an [`EditorSession`] inside the module (see `editor.rs`); an import
//! produces one, and export, save, and every edit work on it.

mod editor;

use plungle_core::bandplan::Bandplan;
use plungle_core::diagnostics::{Code, Diagnostic, Diagnostics, Fatal};
use plungle_core::drivers::{self, DriverInfo};
use plungle_core::model::{Codeplug, Counts};
use plungle_core::ops::{self, DetectionResult, ImportOptions, Output, PLUNGLE_JSON};
use plungle_core::text::TextEncoding;
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

pub use editor::{EditorSession, SessionResult};

/// Runs once when the module is instantiated: send Rust panic messages to `console.error`
/// (the worker captures them for the bug report). Not needed natively, where panics print.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen(start)]
fn start() {
    std::panic::set_hook(Box::new(console_error_panic_hook::hook));
}

/// The plungle version.
#[wasm_bindgen]
pub fn version() -> String {
    plungle_core::version_full()
}

// ---------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------

/// Serializes a response. Serialization of our own plain structs can't realistically fail, but
/// if it does the page still gets a well-formed error diagnostic instead of a throw.
fn to_json<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_else(|e| {
        let message = format!("could not serialize the result: {e}").replace('"', "'");
        format!(
            r#"{{"value":null,"name":null,"is_zip":false,"diagnostics":[{{"code":"I0001","severity":"error","message":"{message}"}}]}}"#
        )
    })
}

/// A diagnostic for a problem in the call itself (bad options), not in the user's files.
fn internal(message: impl Into<String>) -> Fatal {
    Diagnostic::new(Code::Internal, message)
        .help("This is a bug in plungle. Please report it.")
        .into()
}

/// The active bandplan: the built-in one when `bandplan_json` is empty, else the user's
/// override (re-checked here, so a bad plan can never be used; the page also checks it when
/// it is uploaded and keeps the previous plan on error).
fn resolve_bandplan(bandplan_json: &str, diags: &mut Diagnostics) -> Result<Bandplan, Fatal> {
    if bandplan_json.trim().is_empty() {
        Ok(Bandplan::default_us())
    } else {
        Bandplan::parse("bandplan.json", bandplan_json.as_bytes(), diags)
    }
}

// ---------------------------------------------------------------------------------------------
// Formats
// ---------------------------------------------------------------------------------------------

/// Describes every format the page can read or write: the drivers plus plungle JSON.
/// Returns a JSON array of driver infos (`DriverInfo` as serialized by the core); plungle JSON
/// has the same shape with `limits: null`.
#[wasm_bindgen]
pub fn formats() -> String {
    let mut list: Vec<serde_json::Value> = vec![serde_json::json!({
        "id": PLUNGLE_JSON,
        "name": "plungle JSON",
        "radios": [],
        "cps": "plungle shared format",
        "can_parse": true,
        "can_generate": true,
        "limits": null,
        "files": ["codeplug.json"],
        "export_instructions":
            "Choose the .json file that plungle (or a hand edit of one) saved earlier.",
        "import_instructions":
            "Load the .json file in plungle and convert it to the format of your radio's CPS.",
    })];
    for driver in drivers::all() {
        let info: &DriverInfo = driver.info();
        if let Ok(value) = serde_json::to_value(info) {
            list.push(value);
        }
    }
    to_json(&list)
}

// ---------------------------------------------------------------------------------------------
// Import
// ---------------------------------------------------------------------------------------------

/// Options for [`Upload::import`], as JSON: `{"format": "<driver id>", "encoding": "<label>"}`.
/// Both are optional (missing = auto-detect).
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ImportOptionsJson {
    format: Option<String>,
    encoding: Option<String>,
}

#[derive(Serialize)]
struct FileEntry {
    path: String,
    size: usize,
}

/// What a successful import returns (the codeplug itself stays in the [`EditorSession`]).
#[derive(Serialize)]
struct ImportValue {
    /// The format that was read (driver id or `plungle_json`).
    format: String,
    counts: Counts,
    /// The files of the package after unzipping and prefix stripping.
    files: Vec<FileEntry>,
    /// The bandplan the codeplug was validated against.
    bandplan: BandplanSummary,
}

#[derive(Serialize)]
struct BandplanSummary {
    name: String,
    description: Option<String>,
}

#[derive(Serialize)]
struct ImportResponse {
    value: Option<ImportValue>,
    diagnostics: Diagnostics,
    /// Formats the files might be in, most likely first (also filled when import failed).
    detected: Vec<DetectionResult>,
}

/// Files collected from the page, waiting to be imported. JavaScript calls `add_file` once per
/// file (bytes cross the boundary one file at a time) and then `import`.
#[wasm_bindgen]
#[derive(Default)]
pub struct Upload {
    files: Vec<(String, Vec<u8>)>,
}

#[wasm_bindgen]
impl Upload {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Upload {
        Upload::default()
    }

    /// Adds one uploaded file. `path` is the relative path (folder uploads include folders).
    pub fn add_file(&mut self, path: String, bytes: &[u8]) {
        self.files.push((path, bytes.to_vec()));
    }

    /// Unpacks, detects, reads, and validates the files. `meta()` of the result is an
    /// `ImportResponse` as JSON; `take_session()` is the codeplug to edit (none if it failed).
    pub fn import(&self, options_json: &str, bandplan_json: &str) -> SessionResult {
        let (response, session) = run_import(&self.files, options_json, bandplan_json);
        SessionResult::new(to_json(&response), session)
    }
}

fn run_import(
    files: &[(String, Vec<u8>)],
    options_json: &str,
    bandplan_json: &str,
) -> (ImportResponse, Option<EditorSession>) {
    let mut diags = Diagnostics::new();
    let mut detected = Vec::new();
    let result = import_inner(
        files,
        options_json,
        bandplan_json,
        &mut diags,
        &mut detected,
    );
    // A fatal problem is already in `diags`; there is just no value and no session then.
    let (value, session) = match result {
        Ok((value, session)) => (Some(value), Some(session)),
        Err(()) => (None, None),
    };
    let response = ImportResponse {
        value,
        diagnostics: diags,
        detected,
    };
    (response, session)
}

fn import_inner(
    files: &[(String, Vec<u8>)],
    options_json: &str,
    bandplan_json: &str,
    diags: &mut Diagnostics,
    detected: &mut Vec<DetectionResult>,
) -> Result<(ImportValue, EditorSession), ()> {
    // Each step's fatal diagnostic is recorded in `diags`; later steps are skipped.
    let record = |diags: &mut Diagnostics, fatal: Fatal| diags.push(*fatal.0);

    let options = parse_import_options(options_json).map_err(|f| record(diags, f))?;
    let bandplan = resolve_bandplan(bandplan_json, diags).map_err(|f| record(diags, f))?;

    let loaded = ops::load_files(files.to_vec());
    diags.extend(loaded.diagnostics);
    let package = loaded.value.ok_or(())?;

    *detected = ops::detect(&package);

    let outcome = ops::import(&package, &options, &bandplan);
    diags.extend(outcome.diagnostics);
    let imported = outcome.value.ok_or(())?;

    let value = ImportValue {
        format: imported.format,
        counts: imported.counts,
        files: package
            .iter()
            .map(|f| FileEntry {
                path: f.path.clone(),
                size: f.bytes.len(),
            })
            .collect(),
        bandplan: BandplanSummary {
            name: bandplan.name.clone(),
            description: bandplan.description.clone(),
        },
    };
    Ok((value, EditorSession::new(imported.codeplug, bandplan)))
}

fn parse_import_options(options_json: &str) -> Result<ImportOptions, Fatal> {
    let raw: ImportOptionsJson = if options_json.trim().is_empty() {
        ImportOptionsJson::default()
    } else {
        serde_json::from_str(options_json)
            .map_err(|e| internal(format!("bad import options: {e}")))?
    };
    let encoding = match raw.encoding.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(label) => Some(TextEncoding::from_label(label).ok_or_else(|| {
            Diagnostic::new(
                Code::UnknownEncoding,
                format!("unknown text encoding \"{label}\""),
            )
            .help("Choose an encoding from the list, or use Auto.")
        })?),
    };
    Ok(ImportOptions {
        format: raw.format.filter(|f| !f.is_empty()),
        encoding,
    })
}

// ---------------------------------------------------------------------------------------------
// Export
// ---------------------------------------------------------------------------------------------

/// The JSON half of an export result.
#[derive(Serialize)]
struct ExportMeta {
    /// File name for the download (`None` when the export failed).
    name: Option<String>,
    /// True when `bytes` is a zip of several files.
    is_zip: bool,
    diagnostics: Diagnostics,
}

/// Result of `EditorSession::export`: metadata as JSON plus the file's bytes.
#[wasm_bindgen]
pub struct ExportResult {
    meta: String,
    bytes: Vec<u8>,
}

#[wasm_bindgen]
impl ExportResult {
    /// `{name, is_zip, diagnostics}` as JSON.
    pub fn meta(&self) -> String {
        self.meta.clone()
    }

    /// The file to download (empty if the export failed).
    pub fn bytes(&self) -> Vec<u8> {
        self.bytes.clone()
    }
}

/// Writes a codeplug in the format `target` (a driver id or `plungle_json`); called by
/// `EditorSession::export`. Multi-file results are always returned as one zip (REQUIREMENTS
/// R-PKG-03). The page must ask for confirmation before saving a result whose diagnostics
/// contain errors.
pub(crate) fn export_codeplug(codeplug: &Codeplug, target: &str) -> ExportResult {
    let mut diags = Diagnostics::new();
    let output = export_inner(codeplug, target, &mut diags);
    // On failure the reason is already in `diags`.
    let (name, is_zip, bytes) = match output {
        Ok((name, is_zip, bytes)) => (Some(name), is_zip, bytes),
        Err(()) => (None, false, Vec::new()),
    };
    ExportResult {
        meta: to_json(&ExportMeta {
            name,
            is_zip,
            diagnostics: diags,
        }),
        bytes,
    }
}

/// Returns (file name, is_zip, bytes). `Err(())` means nothing was produced and the reason has
/// been added to `diags`.
fn export_inner(
    codeplug: &Codeplug,
    target: &str,
    diags: &mut Diagnostics,
) -> Result<(String, bool, Vec<u8>), ()> {
    let record = |diags: &mut Diagnostics, fatal: Fatal| diags.push(*fatal.0);

    let outcome = ops::export(codeplug, target);
    diags.extend(outcome.diagnostics);
    match outcome.value.ok_or(())? {
        Output::File { name, bytes } => Ok((name, false, bytes)),
        Output::Package(files) => {
            let zip = ops::zip_output(&files, target).map_err(|f| record(diags, f))?;
            Ok((format!("{target}.zip"), true, zip))
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Bandplan
// ---------------------------------------------------------------------------------------------

/// The built-in bandplan as pretty JSON (to download as a starting point for editing).
#[wasm_bindgen]
pub fn default_bandplan() -> String {
    Bandplan::default_us().to_json()
}

#[derive(Serialize)]
struct BandplanCheck {
    /// False when the file can't be used (errors); the page then keeps the previous plan.
    ok: bool,
    name: Option<String>,
    description: Option<String>,
    bands: usize,
    diagnostics: Diagnostics,
}

/// Checks an uploaded bandplan file. Returns a `BandplanCheck` as JSON.
#[wasm_bindgen]
pub fn check_bandplan(bytes: &[u8]) -> String {
    let mut diags = Diagnostics::new();
    let result = Bandplan::parse("bandplan.json", bytes, &mut diags);
    let check = match result {
        Ok(plan) => BandplanCheck {
            // Warnings are acceptable; any error rejects the file.
            ok: !diags.has_errors(),
            name: Some(plan.name.clone()),
            description: plan.description.clone(),
            bands: plan.bands.len(),
            diagnostics: diags,
        },
        Err(fatal) => {
            diags.push(*fatal.0);
            BandplanCheck {
                ok: false,
                name: None,
                description: None,
                bands: 0,
                diagnostics: diags,
            }
        }
    };
    to_json(&check)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn sample_codeplug_json() -> String {
        // The smallest useful plungle JSON: one FM simplex channel.
        r#"{
            "plungle_format": 1,
            "channels": [{
                "id": "simplex", "name": "Simplex",
                "rx_frequency": 146520000, "tx_frequency": 146520000,
                "mode": "fm", "bandwidth": 25000
            }]
        }"#
        .to_string()
    }

    fn parse(json: &str) -> Value {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn formats_lists_plungle_json_first() {
        let list = parse(&formats());
        assert_eq!(list[0]["id"], "plungle_json");
        assert_eq!(list[0]["can_generate"], true);
    }

    /// Imports the sample codeplug and returns its meta and session.
    fn open_sample() -> (Value, EditorSession) {
        let mut upload = Upload::new();
        upload.add_file("my plan.json".into(), sample_codeplug_json().as_bytes());
        let mut result = upload.import("", "");
        let session = result.take_session().expect("import should give a session");
        assert!(result.take_session().is_none(), "the session is taken once");
        (parse(&result.meta()), session)
    }

    #[test]
    fn json_import_then_export_round_trips() {
        let (response, session) = open_sample();
        assert_eq!(response["value"]["format"], "plungle_json");
        assert_eq!(response["value"]["counts"]["channels"], 1);
        assert_eq!(response["value"]["files"][0]["path"], "my plan.json");
        assert!(
            response["value"]["codeplug"].is_null(),
            "the body stays in wasm"
        );
        assert_eq!(response["detected"][0]["driver"], "plungle_json");

        let out = session.export("plungle_json");
        let meta = parse(&out.meta());
        assert_eq!(meta["is_zip"], false);
        assert_eq!(meta["name"], "codeplug.json");
        let again: Value = serde_json::from_slice(&out.bytes()).unwrap();
        assert_eq!(again["channels"][0]["name"], "Simplex");
    }

    #[test]
    fn garbage_gives_diagnostics_not_a_throw() {
        let mut upload = Upload::new();
        upload.add_file("junk.bin".into(), &[0, 159, 146, 150, 1, 2, 3]);
        let mut result = upload.import("", "");
        let response = parse(&result.meta());
        assert!(response["value"].is_null());
        assert!(result.take_session().is_none());
        assert!(!response["diagnostics"].as_array().unwrap().is_empty());
    }

    #[test]
    fn empty_upload_is_an_error_diagnostic() {
        let response = parse(&Upload::new().import("", "").meta());
        assert_eq!(response["diagnostics"][0]["severity"], "error");
    }

    #[test]
    fn bad_options_and_unknown_targets_are_reported() {
        let mut upload = Upload::new();
        upload.add_file("a.json".into(), sample_codeplug_json().as_bytes());
        let response = parse(&upload.import(r#"{"encoding": "klingon"}"#, "").meta());
        assert_eq!(response["diagnostics"][0]["code"], "T0005");
        let response = parse(&upload.import("not json", "").meta());
        assert_eq!(response["diagnostics"][0]["code"], "I0001");

        let (_, session) = open_sample();
        let out = session.export("no_such_driver");
        let meta = parse(&out.meta());
        assert!(meta["name"].is_null());
        assert_eq!(meta["diagnostics"][0]["code"], "P0007");
        assert!(out.bytes().is_empty());
    }

    #[test]
    fn editing_updates_the_view_and_undo_redo_work() {
        let (_, mut session) = open_sample();
        // The first update returns everything.
        let first = parse(&session.update());
        assert_eq!(
            first["delta"]["kinds"]["channel"]["rows"][0]["id"],
            "simplex"
        );
        assert!(first["applied"].is_null());
        assert_eq!(first["can_undo"], false);

        let set =
            r#"{"op":"set","kind":"channel","ids":["simplex"],"field":"name","value":"Calling"}"#;
        let update = parse(&session.apply(set));
        assert_eq!(update["applied"]["ok"], true);
        assert_eq!(
            update["delta"]["kinds"]["channel"]["rows"][0]["cells"]["name"],
            "Calling"
        );
        assert_eq!(update["can_undo"], true);

        let dup =
            r#"{"op":"duplicate","kind":"channel","ids":["simplex"],"with_membership":false}"#;
        let update = parse(&session.apply(dup));
        assert_eq!(update["applied"]["created"].as_array().unwrap().len(), 1);
        assert_eq!(update["delta"]["counts"]["channels"], 2);

        let update = parse(&session.undo());
        assert_eq!(update["delta"]["counts"]["channels"], 1);
        assert_eq!(update["can_redo"], true);
        let update = parse(&session.redo());
        assert_eq!(update["delta"]["counts"]["channels"], 2);

        let saved = parse(&session.save_json());
        assert_eq!(saved["channels"][0]["name"], "Calling");
    }

    #[test]
    fn unreadable_or_refused_edits_change_nothing() {
        let (_, mut session) = open_sample();
        session.update();
        for bad in [
            "",
            "{",
            r#"{"op":"explode"}"#,
            r#"{"op":"delete","kind":"nope","ids":[]}"#,
        ] {
            let update = parse(&session.apply(bad));
            assert_eq!(update["applied"]["ok"], false, "{bad}");
            assert_eq!(update["applied"]["diagnostics"][0]["severity"], "error");
            assert_eq!(update["can_undo"], false);
        }
        let refused = r#"{"op":"set","kind":"channel","ids":["nope"],"field":"name","value":"x"}"#;
        let update = parse(&session.apply(refused));
        assert_eq!(update["applied"]["ok"], false);
        assert_eq!(update["delta"]["kinds"], serde_json::json!({}));
    }

    #[test]
    fn fields_sorting_and_settings() {
        let (_, mut session) = open_sample();
        let fields = parse(&session.fields());
        assert_eq!(fields["channel"][0]["key"], "name");
        assert_eq!(fields["radio_id"][0]["key"], "name");
        assert_eq!(
            parse(&session.sorted_ids("channel", "name", true)),
            serde_json::json!(["simplex"])
        );
        assert_eq!(
            parse(&session.sorted_ids("nope", "name", false)),
            serde_json::json!([])
        );

        let update = parse(&session.set_check_target("no_such_driver"));
        assert_eq!(update["applied"]["ok"], false);
        assert_eq!(update["applied"]["diagnostics"][0]["severity"], "error");
        assert_eq!(
            parse(&session.set_check_target("plungle_json"))["applied"]["ok"],
            true
        );

        let update = parse(&session.set_bandplan("garbage"));
        assert_eq!(
            update["applied"]["ok"], false,
            "an unusable bandplan is refused"
        );
        let update = parse(&session.set_bandplan(&default_bandplan()));
        assert_eq!(update["applied"]["ok"], true);
    }

    #[test]
    fn select_bands_conflicts_and_merge() {
        let (_, mut session) = open_sample();
        session.update();

        let sel = r#"{"kind":"channel","match":{"field":{"field":"name","op":"contains","value":"rep"}}}"#;
        assert!(
            parse(&session.select(sel))["ids"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        let sel = r#"{"kind":"channel","match":{"all":[{"field":{"field":"mode","op":"is","value":"fm"}},{"position":{"from":1,"to":1}}]}}"#;
        assert_eq!(
            parse(&session.select(sel))["ids"],
            serde_json::json!(["simplex"])
        );
        // Invalid and unreadable selections select nothing and explain why.
        let bad = r#"{"kind":"channel","match":{"field":{"field":"nope","op":"is","value":"x"}}}"#;
        let result = parse(&session.select(bad));
        assert_eq!(result["ids"], serde_json::json!([]));
        assert_eq!(result["diagnostics"][0]["code"], "Q0001");
        let result = parse(&session.select("{"));
        assert_eq!(result["diagnostics"][0]["severity"], "error");

        let bands = parse(&session.bands());
        assert!(
            bands
                .as_array()
                .unwrap()
                .iter()
                .any(|b| b == "Amateur 70cm")
        );

        // Merging the same codeplug: everything is identical, nothing is added.
        let (_, incoming) = open_sample();
        let conflicts = parse(&session.conflicts(&incoming));
        assert_eq!(conflicts[0]["identical"], true);
        let update = parse(&session.merge(&incoming, ""));
        assert_eq!(update["applied"]["ok"], true);
        assert_eq!(update["applied"]["created"], serde_json::json!([]));
        assert_eq!(update["delta"]["counts"]["channels"], 1);
        let update = parse(&session.merge(&incoming, "{"));
        assert_eq!(update["applied"]["ok"], false);
    }

    #[test]
    fn new_empty_and_open_json() {
        let mut result = EditorSession::new_empty("");
        let mut session = result.take_session().expect("empty session");
        assert_eq!(parse(&session.update())["delta"]["counts"]["channels"], 0);
        let mut bad = EditorSession::new_empty("garbage");
        assert!(bad.take_session().is_none());
        assert_eq!(parse(&bad.meta())["diagnostics"][0]["severity"], "error");

        let mut opened = EditorSession::open_json(&sample_codeplug_json(), "");
        let mut session = opened.take_session().expect("opens");
        assert_eq!(parse(&session.update())["delta"]["counts"]["channels"], 1);
        let mut failed = EditorSession::open_json("{", "");
        assert!(failed.take_session().is_none());
        assert_eq!(parse(&failed.meta())["diagnostics"][0]["severity"], "error");
    }

    #[test]
    fn default_bandplan_is_json_and_checks_out() {
        let text = default_bandplan();
        assert!(serde_json::from_str::<Value>(&text).is_ok());
        let check = parse(&check_bandplan(text.as_bytes()));
        assert_eq!(check["ok"], true);
        let check = parse(&check_bandplan(b"garbage"));
        assert_eq!(check["bands"], 0);
    }
}
