//! End-to-end tests: run the `plungle` binary and check its output and exit status.
//!
//! Most tests use only the `plungle_json` format, so they don't depend on any driver; the merge and
//! `--select` tests at the end also read fixtures (OpenGD77 and CHIRP).

// Tests may unwrap: a failure is the point. (clippy.toml only covers `#[test]` functions, not the
// helper functions in this file.)
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

/// A small valid codeplug: one FM simplex channel (146.52 MHz) in one zone.
const SMALL_CODEPLUG: &str = r#"{
  "plungle_format": 1,
  "channels": [
    {"id": "calling", "name": "Calling", "rx_frequency": 146520000,
     "tx_frequency": 146520000, "mode": "fm", "bandwidth": 25000}
  ],
  "zones": [{"id": "local", "name": "Local", "channels": ["calling"]}]
}"#;

/// Like the small codeplug, but two zones share an id: the shared-format reader reports error
/// S0004 (and nothing else is wrong with it).
const DUPLICATE_IDS: &str = r#"{
  "plungle_format": 1,
  "channels": [
    {"id": "calling", "name": "Calling", "rx_frequency": 146520000,
     "tx_frequency": 146520000, "mode": "fm", "bandwidth": 25000}
  ],
  "zones": [
    {"id": "a", "name": "A", "channels": ["calling"]},
    {"id": "a", "name": "B", "channels": ["calling"]}
  ]
}"#;

/// A scratch folder under the system temp dir, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> TempDir {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!(
            "plungle-cli-test-{}-{n}-{label}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        TempDir(path)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn write(&self, name: &str, contents: &str) -> PathBuf {
        let path = self.path(name);
        fs::write(&path, contents).unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn plungle(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_plungle"))
        .args(args)
        .env_remove("NO_COLOR")
        .output()
        .unwrap()
}

fn arg(path: &Path) -> &str {
    path.to_str().unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn exit_code(output: &Output) -> i32 {
    output.status.code().unwrap()
}

#[test]
fn models_lists_plungle_json() {
    let out = plungle(&["models"]);
    assert_eq!(exit_code(&out), 0);
    assert!(stdout(&out).contains("plungle_json"));
    assert_eq!(stderr(&out), "");
}

#[test]
fn models_json_is_a_list_of_formats() {
    let out = plungle(&["models", "--diagnostics", "json"]);
    assert_eq!(exit_code(&out), 0);
    let formats: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    let first = &formats.as_array().unwrap()[0];
    assert_eq!(first["id"], "plungle_json");
    assert_eq!(first["can_parse"], true);
    assert_eq!(first["can_generate"], true);
}

#[test]
fn json_round_trip_through_parse_and_generate() {
    let dir = TempDir::new("roundtrip");
    let input = dir.write("in.json", SMALL_CODEPLUG);

    // parse: plungle JSON -> plungle JSON
    let parsed = dir.path("parsed.json");
    let out = plungle(&["parse", "plungle_json", arg(&input), arg(&parsed)]);
    assert_eq!(exit_code(&out), 0, "{}", stderr(&out));
    assert_eq!(stdout(&out), "", "data and diagnostics must not use stdout");
    assert!(
        stderr(&out).contains("wrote 1 channel, 1 zone to"),
        "{}",
        stderr(&out)
    );

    // generate into a folder: the single output file is named codeplug.json
    let folder = dir.path("generated");
    let out = plungle(&["generate", "plungle_json", arg(&parsed), arg(&folder)]);
    assert_eq!(exit_code(&out), 0, "{}", stderr(&out));
    let generated = folder.join("codeplug.json");
    assert!(generated.is_file());

    // generate to a file name with an extension: written as that file
    let single = dir.path("single.json");
    let out = plungle(&["generate", "plungle_json", arg(&parsed), arg(&single)]);
    assert_eq!(exit_code(&out), 0, "{}", stderr(&out));
    assert_eq!(fs::read(&single).unwrap(), fs::read(&generated).unwrap());

    // parsing the generated file again changes nothing
    let again = dir.path("again.json");
    let out = plungle(&["parse", "auto", arg(&generated), arg(&again)]);
    assert_eq!(exit_code(&out), 0, "{}", stderr(&out));
    assert_eq!(fs::read(&again).unwrap(), fs::read(&parsed).unwrap());
}

#[test]
fn convert_json_to_json() {
    let dir = TempDir::new("convert");
    let input = dir.write("in.json", SMALL_CODEPLUG);
    let output = dir.path("out");
    let out = plungle(&[
        "convert",
        "plungle_json",
        "plungle_json",
        arg(&input),
        arg(&output),
    ]);
    assert_eq!(exit_code(&out), 0, "{}", stderr(&out));
    assert!(output.join("codeplug.json").is_file());
}

#[test]
fn parse_prints_codeplug_on_stdout_and_summary_on_stderr() {
    let dir = TempDir::new("stdout");
    let input = dir.write("in.json", SMALL_CODEPLUG);
    let out = plungle(&["parse", "plungle_json", arg(&input)]);
    assert_eq!(exit_code(&out), 0, "{}", stderr(&out));
    let codeplug: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(codeplug["zones"].as_array().unwrap().len(), 1);
    assert!(stderr(&out).starts_with("plungle: "), "{}", stderr(&out));
    assert!(stderr(&out).contains("wrote 1 channel, 1 zone to stdout"));
}

#[test]
fn auto_reports_the_detected_format() {
    let dir = TempDir::new("auto");
    let input = dir.write("in.json", SMALL_CODEPLUG);
    let out = plungle(&["parse", "auto", arg(&input)]);
    assert_eq!(exit_code(&out), 0, "{}", stderr(&out));
    assert!(stderr(&out).contains("detected format plungle_json"));
}

#[test]
fn folder_input_skips_hidden_files() {
    // plungle JSON is only recognized when it is the only file, so the hidden file must be
    // skipped for detection to work.
    let dir = TempDir::new("hidden");
    let package = dir.path("package");
    fs::create_dir(&package).unwrap();
    fs::write(package.join("codeplug.json"), SMALL_CODEPLUG).unwrap();
    fs::write(package.join(".DS_Store"), "junk").unwrap();
    let out = plungle(&["parse", "auto", arg(&package)]);
    assert_eq!(exit_code(&out), 0, "{}", stderr(&out));
    assert!(stderr(&out).contains("detected format plungle_json"));
}

#[test]
fn validate_reports_errors_with_exit_status_1() {
    let dir = TempDir::new("validate");
    let input = dir.write("dup.json", DUPLICATE_IDS);
    let out = plungle(&["validate", arg(&input)]);
    assert_eq!(exit_code(&out), 1);
    let text = stderr(&out);
    assert!(text.contains("error[S0004]"), "{text}");
    assert!(text.contains("help:"), "{text}");
    assert!(text.contains("plungle: 1 error"), "{text}");
    assert_eq!(stdout(&out), "");
}

#[test]
fn validate_accepts_a_small_codeplug() {
    let dir = TempDir::new("validate-ok");
    let input = dir.write("in.json", SMALL_CODEPLUG);
    let out = plungle(&["validate", "--from", "plungle_json", arg(&input)]);
    assert_eq!(exit_code(&out), 0, "{}", stderr(&out));
    let text = stderr(&out);
    assert!(text.contains("plungle: "), "{text}");
    assert!(
        text.contains("checked 1 channel, 1 zone against bandplan"),
        "{text}"
    );
    assert_eq!(stdout(&out), "");
}

#[test]
fn unknown_format_is_an_error_with_help() {
    let dir = TempDir::new("unknown");
    let input = dir.write("in.json", SMALL_CODEPLUG);
    let out = plungle(&["parse", "no_such_radio", arg(&input)]);
    assert_eq!(exit_code(&out), 1);
    let text = stderr(&out);
    assert!(text.contains("unknown format \"no_such_radio\""), "{text}");
    assert!(text.contains("plungle_json"), "{text}");

    let out = plungle(&[
        "generate",
        "no_such_radio",
        arg(&input),
        arg(&dir.path("o")),
    ]);
    assert_eq!(exit_code(&out), 1);
    assert!(stderr(&out).contains("unknown format"));
    assert!(!dir.path("o").exists());
}

#[test]
fn missing_input_exits_1_with_a_message() {
    let dir = TempDir::new("missing");
    let missing = dir.path("does-not-exist");
    let out = plungle(&["parse", "auto", arg(&missing)]);
    assert_eq!(exit_code(&out), 1);
    assert!(stderr(&out).contains("input not found"), "{}", stderr(&out));
    assert_eq!(stdout(&out), "");
}

#[test]
fn bad_encoding_is_a_usage_error() {
    let dir = TempDir::new("encoding");
    let input = dir.write("in.json", SMALL_CODEPLUG);
    let out = plungle(&["--encoding", "klingon", "parse", "auto", arg(&input)]);
    assert_eq!(exit_code(&out), 2);
    let text = stderr(&out);
    assert!(text.contains("unknown text encoding"), "{text}");
    assert!(text.contains("windows-1252"), "{text}");

    // A real label is accepted, before or after the subcommand.
    let out = plungle(&["parse", "auto", arg(&input), "--encoding", "windows-1252"]);
    assert_eq!(exit_code(&out), 0, "{}", stderr(&out));
}

#[test]
fn usage_errors_exit_2() {
    assert_eq!(exit_code(&plungle(&[])), 2);
    assert_eq!(exit_code(&plungle(&["frobnicate"])), 2);
    assert_eq!(exit_code(&plungle(&["parse"])), 2);
    assert_eq!(exit_code(&plungle(&["--color", "purple", "models"])), 2);
    assert_eq!(exit_code(&plungle(&["-q", "-v", "models"])), 2);
}

#[test]
fn refuses_to_write_into_a_non_empty_folder_without_force() {
    let dir = TempDir::new("force");
    let input = dir.write("in.json", SMALL_CODEPLUG);
    let target = dir.path("out");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("precious.txt"), "keep me").unwrap();

    let out = plungle(&["generate", "plungle_json", arg(&input), arg(&target)]);
    assert_eq!(exit_code(&out), 1);
    let text = stderr(&out);
    assert!(text.contains("already has files in it"), "{text}");
    assert!(text.contains("--force"), "{text}");
    assert!(!target.join("codeplug.json").exists());

    let out = plungle(&[
        "generate",
        "plungle_json",
        arg(&input),
        arg(&target),
        "--force",
    ]);
    assert_eq!(exit_code(&out), 0, "{}", stderr(&out));
    assert!(target.join("codeplug.json").is_file());
    assert_eq!(
        fs::read_to_string(target.join("precious.txt")).unwrap(),
        "keep me"
    );

    // An empty existing folder is fine without --force.
    let empty = dir.path("empty");
    fs::create_dir(&empty).unwrap();
    let out = plungle(&["generate", "plungle_json", arg(&input), arg(&empty)]);
    assert_eq!(exit_code(&out), 0, "{}", stderr(&out));
}

#[test]
fn json_diagnostics_go_to_stdout_when_no_data_does() {
    let dir = TempDir::new("json-diag");
    let input = dir.write("dup.json", DUPLICATE_IDS);
    let out = plungle(&["validate", arg(&input), "--diagnostics", "json"]);
    assert_eq!(exit_code(&out), 1);
    assert_eq!(stderr(&out), "");
    let report: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(report["command"], "validate");
    assert_eq!(report["success"], false);
    assert_eq!(report["exit_code"], 1);
    assert_eq!(report["counts"]["errors"], 1);
    let first = &report["diagnostics"][0];
    assert_eq!(first["code"], "S0004");
    assert_eq!(first["severity"], "error");
    assert!(first["message"].is_string());
}

#[test]
fn json_diagnostics_go_to_stderr_when_the_codeplug_uses_stdout() {
    let dir = TempDir::new("json-stdout");
    let input = dir.write("in.json", SMALL_CODEPLUG);
    let out = plungle(&["parse", "auto", arg(&input), "--diagnostics", "json"]);
    assert_eq!(exit_code(&out), 0, "{}", stderr(&out));
    let codeplug: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert!(codeplug.get("plungle_format").is_some());
    let report: serde_json::Value = serde_json::from_str(&stderr(&out)).unwrap();
    assert_eq!(report["success"], true);
    assert_eq!(report["detected_format"], "plungle_json");
    assert!(report["diagnostics"].is_array());
}

#[test]
fn json_report_includes_command_line_errors() {
    let dir = TempDir::new("json-error");
    let out = plungle(&[
        "parse",
        "auto",
        arg(&dir.path("nope")),
        "x.json",
        "--diagnostics",
        "json",
    ]);
    assert_eq!(exit_code(&out), 1);
    let report: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(report["success"], false);
    assert!(
        report["error"]
            .as_str()
            .unwrap()
            .contains("input not found")
    );
}

#[test]
fn quiet_hides_the_summary_but_not_errors() {
    let dir = TempDir::new("quiet");
    let good = dir.write("in.json", SMALL_CODEPLUG);
    let out = plungle(&["parse", "auto", arg(&good), arg(&dir.path("o.json")), "-q"]);
    assert_eq!(exit_code(&out), 0);
    assert_eq!(stderr(&out), "");

    let bad = dir.write("dup.json", DUPLICATE_IDS);
    let out = plungle(&["validate", arg(&bad), "-q"]);
    assert_eq!(exit_code(&out), 1);
    assert!(stderr(&out).contains("error[S0004]"));
    assert!(!stderr(&out).contains("plungle: 1 error"));
}

#[test]
fn color_is_off_unless_requested() {
    let dir = TempDir::new("color");
    let bad = dir.write("dup.json", DUPLICATE_IDS);
    let plain = plungle(&["validate", arg(&bad)]);
    assert!(!stderr(&plain).contains('\x1b'));
    let colored = plungle(&["validate", arg(&bad), "--color", "always"]);
    assert!(stderr(&colored).contains("\x1b[1;31merror[S0004]"));
    let never = plungle(&["validate", arg(&bad), "--color", "never"]);
    assert!(!stderr(&never).contains('\x1b'));
}

#[test]
fn errors_still_write_the_output_and_say_so() {
    let dir = TempDir::new("with-errors");
    let bad = dir.write("dup.json", DUPLICATE_IDS);
    let out_path = dir.path("out.json");
    let out = plungle(&["parse", "plungle_json", arg(&bad), arg(&out_path)]);
    assert_eq!(exit_code(&out), 1);
    assert!(
        out_path.is_file(),
        "output should be written despite errors"
    );
    assert!(
        stderr(&out).contains("the output has errors"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn unreadable_json_writes_nothing() {
    let dir = TempDir::new("garbage");
    let bad = dir.write("bad.json", "{ this is not json");
    let out_path = dir.path("out.json");
    let out = plungle(&["parse", "plungle_json", arg(&bad), arg(&out_path)]);
    assert_eq!(exit_code(&out), 1);
    assert!(!out_path.exists());
    assert!(stderr(&out).contains("error[S0001]"), "{}", stderr(&out));
    assert!(stderr(&out).contains("nothing was written"));
}

#[test]
fn missing_bandplan_file_is_reported() {
    let dir = TempDir::new("bandplan");
    let input = dir.write("in.json", SMALL_CODEPLUG);
    let out = plungle(&[
        "--bandplan",
        arg(&dir.path("missing.json")),
        "validate",
        arg(&input),
    ]);
    assert_eq!(exit_code(&out), 1);
    assert!(stderr(&out).contains("bandplan"), "{}", stderr(&out));
}

#[cfg(debug_assertions)]
#[test]
fn internal_errors_exit_70_with_a_bug_report_hint() {
    let out = Command::new(env!("CARGO_BIN_EXE_plungle"))
        .arg("models")
        .env("PLUNGLE_TEST_PANIC", "1")
        .output()
        .unwrap();
    assert_eq!(exit_code(&out), 70);
    let text = stderr(&out);
    assert!(text.contains("plungle hit an internal error"), "{text}");
    assert!(text.contains("https://github.com/ayoungblood/plungle/issues"));
    assert!(text.contains(plungle_core::VERSION));
}

#[test]
fn version_flag_prints_the_version() {
    let out = plungle(&["--version"]);
    assert_eq!(exit_code(&out), 0);
    assert!(stdout(&out).contains(plungle_core::VERSION));
}

#[test]
fn refuses_to_overwrite_an_existing_file_or_zip_without_force() {
    let dir = TempDir::new("overwrite");
    let input = dir.write("in.json", SMALL_CODEPLUG);

    // parse -> existing JSON file
    let keep = dir.write("keep.json", "keep me");
    let out = plungle(&["parse", "plungle_json", arg(&input), arg(&keep)]);
    assert_eq!(exit_code(&out), 1);
    assert!(stderr(&out).contains("already exists"), "{}", stderr(&out));
    assert!(stderr(&out).contains("--force"), "{}", stderr(&out));
    assert_eq!(fs::read_to_string(&keep).unwrap(), "keep me");

    // generate -> existing single file and existing zip
    for name in ["single.json", "old.zip"] {
        let existing = dir.write(name, "keep me");
        let out = plungle(&["generate", "plungle_json", arg(&input), arg(&existing)]);
        assert_eq!(exit_code(&out), 1, "{name}");
        assert!(stderr(&out).contains("already exists"), "{}", stderr(&out));
        assert_eq!(fs::read_to_string(&existing).unwrap(), "keep me");
    }

    // convert -> existing file
    let out = plungle(&["convert", "auto", "plungle_json", arg(&input), arg(&keep)]);
    assert_eq!(exit_code(&out), 1);
    assert_eq!(fs::read_to_string(&keep).unwrap(), "keep me");

    // --force replaces it
    let out = plungle(&["parse", "plungle_json", arg(&input), arg(&keep), "--force"]);
    assert_eq!(exit_code(&out), 0, "{}", stderr(&out));
    assert!(
        fs::read_to_string(&keep)
            .unwrap()
            .contains("plungle_format")
    );
    let single = dir.path("single.json");
    let out = plungle(&[
        "generate",
        "plungle_json",
        arg(&input),
        arg(&single),
        "--force",
    ]);
    assert_eq!(exit_code(&out), 0, "{}", stderr(&out));
    assert!(
        fs::read_to_string(&single)
            .unwrap()
            .contains("plungle_format")
    );
}

// --- merge and --select ------------------------------------------------------------------------

fn fixture(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(path)
}

/// Like [`SMALL_CODEPLUG`], but the channel "Calling" is on 146.58 MHz (a conflict with it) and
/// there is a second channel, "Extra", in the same-named zone "Local".
const CONFLICTING_CODEPLUG: &str = r#"{
  "plungle_format": 1,
  "channels": [
    {"id": "calling", "name": "Calling", "rx_frequency": 146580000,
     "tx_frequency": 146580000, "mode": "fm", "bandwidth": 25000},
    {"id": "extra", "name": "Extra", "rx_frequency": 146550000,
     "tx_frequency": 146550000, "mode": "fm", "bandwidth": 25000}
  ],
  "zones": [{"id": "local", "name": "Local", "channels": ["extra"]}]
}"#;

/// Parses the plungle JSON on stdout of a successful command.
fn codeplug_on_stdout(output: &Output) -> serde_json::Value {
    assert_eq!(exit_code(output), 0, "{}", stderr(output));
    serde_json::from_str(&stdout(output)).unwrap()
}

/// The `name` of each item of `list` ("channels", "zones", ...).
fn names(codeplug: &serde_json::Value, list: &str) -> Vec<String> {
    codeplug[list]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["name"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn merge_combines_a_folder_and_a_file_to_stdout() {
    let opengd77 = fixture("opengd77_rt3s/basic");
    let chirp = fixture("chirp_generic/basic.csv");

    let one = codeplug_on_stdout(&plungle(&["parse", "opengd77_rt3s", arg(&opengd77)]));
    let two = codeplug_on_stdout(&plungle(&["parse", "chirp_generic", arg(&chirp)]));
    let out = plungle(&["merge", arg(&opengd77), arg(&chirp)]);
    let merged = codeplug_on_stdout(&out);

    // Items of the first input come first, then those of the second (no names are shared).
    let mut expected = names(&one, "channels");
    expected.extend(names(&two, "channels"));
    assert_eq!(names(&merged, "channels"), expected);
    assert_eq!(names(&merged, "zones"), names(&one, "zones"));
    assert_eq!(names(&merged, "talkgroups"), names(&one, "talkgroups"));

    // The formats are detected per input, and each input's problems say where they came from.
    let err = stderr(&out);
    assert!(
        err.contains("detected format opengd77_rt3s (OpenGD77 CPS), chirp_generic"),
        "{err}"
    );
    assert!(err.contains(arg(&opengd77)), "{err}");
    assert!(err.contains(arg(&chirp)), "{err}");
    assert!(err.contains("merged 2 input(s)"), "{err}");
}

#[test]
fn merge_writes_a_file_and_refuses_to_overwrite_it() {
    let dir = TempDir::new("merge-output");
    let one = dir.write("one.json", SMALL_CODEPLUG);
    let two = dir.write("two.json", CONFLICTING_CODEPLUG);
    let result = dir.path("merged.json");

    let out = plungle(&["merge", arg(&one), arg(&two), "-o", arg(&result)]);
    assert_eq!(exit_code(&out), 0, "{}", stderr(&out));
    assert_eq!(stdout(&out), "");
    let merged: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&result).unwrap()).unwrap();
    assert_eq!(names(&merged, "channels"), ["Calling", "Extra"]);

    let out = plungle(&["merge", arg(&one), arg(&two), "-o", arg(&result)]);
    assert_eq!(exit_code(&out), 1);
    assert!(stderr(&out).contains("already exists"), "{}", stderr(&out));
    let out = plungle(&["merge", arg(&one), arg(&two), "-o", arg(&result), "--force"]);
    assert_eq!(exit_code(&out), 0, "{}", stderr(&out));
}

#[test]
fn merge_on_conflict_chooses_what_happens_to_a_same_named_item() {
    let dir = TempDir::new("merge-conflict");
    let one = dir.write("one.json", SMALL_CODEPLUG);
    let two = dir.write("two.json", CONFLICTING_CODEPLUG);
    let run = |how: &[&str]| {
        let mut args = vec!["merge", arg(&one), arg(&two)];
        args.extend_from_slice(how);
        plungle(&args)
    };
    let calling_rx =
        |codeplug: &serde_json::Value| codeplug["channels"][0]["rx_frequency"].as_u64().unwrap();

    // The default is keep-existing: the first "Calling" stays, with a warning.
    let out = run(&[]);
    assert!(stderr(&out).contains("M0002"), "{}", stderr(&out));
    let merged = codeplug_on_stdout(&out);
    assert_eq!(names(&merged, "channels"), ["Calling", "Extra"]);
    assert_eq!(calling_rx(&merged), 146_520_000);
    // The zone "Local" is a conflict as well: keeping the existing one drops the new members.
    assert_eq!(names(&merged, "zones"), ["Local"]);
    assert_eq!(merged["zones"][0]["channels"].as_array().unwrap().len(), 1);

    let merged = codeplug_on_stdout(&run(&["--on-conflict", "keep-existing"]));
    assert_eq!(calling_rx(&merged), 146_520_000);

    let merged = codeplug_on_stdout(&run(&["--on-conflict", "keep-both"]));
    assert_eq!(
        names(&merged, "channels"),
        ["Calling", "Calling 2", "Extra"]
    );
    assert_eq!(names(&merged, "zones"), ["Local", "Local 2"]);

    let merged = codeplug_on_stdout(&run(&["--on-conflict", "replace"]));
    assert_eq!(names(&merged, "channels"), ["Calling", "Extra"]);
    assert_eq!(calling_rx(&merged), 146_580_000);

    let out = run(&["--on-conflict", "combine"]);
    let merged = codeplug_on_stdout(&out);
    assert_eq!(merged["zones"][0]["channels"].as_array().unwrap().len(), 2);

    let out = run(&["--on-conflict", "bogus"]);
    assert_eq!(exit_code(&out), 2);
}

#[test]
fn merge_of_the_fixtures_works_with_every_resolution() {
    let opengd77 = fixture("opengd77_rt3s/basic");
    let chirp = fixture("chirp_generic/basic.csv");
    for how in ["keep-existing", "keep-both", "replace", "combine"] {
        let out = plungle(&[
            "merge",
            arg(&opengd77),
            arg(&chirp),
            arg(&opengd77),
            "--on-conflict",
            how,
        ]);
        // The repeated folder is identical to the first one: merged without a conflict.
        let merged = codeplug_on_stdout(&out);
        assert_eq!(merged["channels"].as_array().unwrap().len(), 38, "{how}");
    }
}

#[test]
fn merge_names_the_input_that_cannot_be_read() {
    let dir = TempDir::new("merge-bad-input");
    let good = dir.write("good.json", SMALL_CODEPLUG);
    let bad = dir.write("bad.json", "this is not a codeplug");
    let out = plungle(&["merge", "--from", "plungle_json", arg(&good), arg(&bad)]);
    assert_eq!(exit_code(&out), 1);
    assert_eq!(stdout(&out), "", "nothing is written when an input fails");
    assert!(stderr(&out).contains(arg(&bad)), "{}", stderr(&out));

    let out = plungle(&["merge", arg(&good), "/no/such/input"]);
    assert_eq!(exit_code(&out), 1);
    assert!(stderr(&out).contains("input not found"), "{}", stderr(&out));

    // At least one input is required; a single input is just read and rewritten.
    assert_eq!(exit_code(&plungle(&["merge"])), 2);
    let out = plungle(&["merge", arg(&good)]);
    assert_eq!(names(&codeplug_on_stdout(&out), "channels"), ["Calling"]);
}

/// A selection that keeps the DMR channels.
const DMR_ONLY: &str = r#"{"kind": "channel",
  "match": {"field": {"field": "mode", "op": "is", "value": "dmr"}}}"#;

#[test]
fn select_on_parse_keeps_only_the_matching_items() {
    let dir = TempDir::new("select-parse");
    let selection = dir.write("dmr.json", DMR_ONLY);
    let input = fixture("opengd77_rt3s/basic");

    let all = codeplug_on_stdout(&plungle(&["parse", "opengd77_rt3s", arg(&input)]));
    let out = plungle(&[
        "parse",
        "opengd77_rt3s",
        arg(&input),
        "--select",
        arg(&selection),
    ]);
    let kept = codeplug_on_stdout(&out);

    let dmr: Vec<&serde_json::Value> = all["channels"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["mode"] == "dmr")
        .collect();
    assert!(!dmr.is_empty() && dmr.len() < all["channels"].as_array().unwrap().len());
    assert_eq!(kept["channels"].as_array().unwrap().len(), dmr.len());
    assert!(
        kept["channels"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["mode"] == "dmr")
    );
    // Zones lose the removed channels; the report says so.
    for zone in kept["zones"].as_array().unwrap() {
        for id in zone["channels"].as_array().unwrap() {
            assert!(
                kept["channels"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|c| c["id"] == *id)
            );
        }
    }
    assert!(stderr(&out).contains("Q0008"), "{}", stderr(&out));
    assert!(
        stderr(&out).contains(&format!("wrote {} channel", dmr.len())),
        "{}",
        stderr(&out)
    );
}

#[test]
fn select_applies_in_order_and_works_on_generate_convert_and_merge() {
    let dir = TempDir::new("select-all");
    let input = dir.write("in.json", CONFLICTING_CODEPLUG);
    let by_name = dir.write(
        "extra.json",
        r#"{"kind": "channel", "match": {"field": {"field": "name", "op": "is", "value": "Extra"}}}"#,
    );
    let none_left = dir.write(
        "calling.json",
        r#"{"kind": "channel", "match": {"field": {"field": "name", "op": "is", "value": "Calling"}}}"#,
    );

    // convert (plungle JSON -> plungle JSON)
    let result = dir.path("out.json");
    let out = plungle(&[
        "convert",
        "auto",
        "plungle_json",
        arg(&input),
        arg(&result),
        "--select",
        arg(&by_name),
    ]);
    assert_eq!(exit_code(&out), 0, "{}", stderr(&out));
    let kept: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&result).unwrap()).unwrap();
    assert_eq!(names(&kept, "channels"), ["Extra"]);

    // generate
    let result = dir.path("gen.json");
    let out = plungle(&[
        "generate",
        "plungle_json",
        arg(&input),
        arg(&result),
        "--select",
        arg(&by_name),
    ]);
    assert_eq!(exit_code(&out), 0, "{}", stderr(&out));
    assert!(!fs::read_to_string(&result).unwrap().contains("Calling"));

    // merge: the selection applies to the merged result, and several selections apply in order
    // (the second finds nothing left to keep).
    let small = dir.write("small.json", SMALL_CODEPLUG);
    let out = plungle(&["merge", arg(&small), arg(&input), "--select", arg(&by_name)]);
    assert_eq!(names(&codeplug_on_stdout(&out), "channels"), ["Extra"]);
    let out = plungle(&[
        "merge",
        arg(&small),
        arg(&input),
        "--select",
        arg(&by_name),
        "--select",
        arg(&none_left),
    ]);
    assert!(names(&codeplug_on_stdout(&out), "channels").is_empty());
}

#[test]
fn bad_selection_files_stop_the_command_with_a_message() {
    let dir = TempDir::new("select-bad");
    let input = dir.write("in.json", SMALL_CODEPLUG);
    let result = dir.path("out.json");
    let run = |selection: &Path| {
        plungle(&[
            "parse",
            "plungle_json",
            arg(&input),
            arg(&result),
            "--select",
            arg(selection),
        ])
    };

    // Not JSON, a misspelled key, and a missing file are command-line errors (exit 1, like a
    // bad --bandplan) that name the file; nothing is written.
    let garbage = dir.write("garbage.json", "not json");
    let out = run(&garbage);
    assert_eq!(exit_code(&out), 1);
    assert!(
        stderr(&out).contains("garbage.json is not a valid selection"),
        "{}",
        stderr(&out)
    );
    assert!(
        stderr(&out).contains("docs/selection.md"),
        "{}",
        stderr(&out)
    );

    let misspelled = dir.write("typo.json", r#"{"kind": "channel", "mach": {"all": []}}"#);
    let out = run(&misspelled);
    assert_eq!(exit_code(&out), 1);
    assert!(
        stderr(&out).contains("not a valid selection"),
        "{}",
        stderr(&out)
    );

    let out = run(&dir.path("missing.json"));
    assert_eq!(exit_code(&out), 1);
    assert!(
        stderr(&out).contains("could not read the selection file"),
        "{}",
        stderr(&out)
    );

    // A well-formed selection with a problem (unknown field) is reported with its Q code.
    let unknown = dir.write(
        "unknown.json",
        r#"{"kind": "channel", "match": {"field": {"field": "colour", "op": "is", "value": "1"}}}"#,
    );
    let out = run(&unknown);
    assert_eq!(exit_code(&out), 1);
    assert!(stderr(&out).contains("Q0001"), "{}", stderr(&out));
    assert!(stderr(&out).contains("unknown.json"), "{}", stderr(&out));
    assert!(
        !result.exists(),
        "nothing is written when the selection is rejected"
    );
}
