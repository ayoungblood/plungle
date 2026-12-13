//! The subcommands. Each one gathers input, calls `plungle_core::ops`, writes output, and adds
//! every diagnostic to the [`Report`]; none of them contains conversion logic.

use std::path::Path;

use plungle_core::bandplan::Bandplan;
use plungle_core::diagnostics::Diagnostics;
use plungle_core::drivers::{self, DriverInfo, Limits};
use plungle_core::model::Codeplug;
use plungle_core::ops::{self, ImportOptions, Imported, Output, PLUNGLE_JSON};
use plungle_core::package::FileSet;
use plungle_core::text::TextEncoding;
use plungle_core::{Diagnostic, json};
use serde::Serialize;

use crate::cli::{Cli, Command, DiagnosticsMode};
use crate::error::CliError;
use crate::input;
use crate::output;
use crate::report::{self, Report, Style, View};

/// What a command did, for the summary line.
pub struct Done {
    /// "wrote 18 channels, 3 zones to out/".
    pub text: String,
    /// Whether something was written (then errors mean "check the output before using it").
    pub wrote_output: bool,
}

/// What a command returns: `Ok(None)` means the diagnostics explain why there is no result.
pub type CommandResult = Result<Option<Done>, CliError>;

/// State shared by the steps of one command.
struct Context {
    encoding: Option<TextEncoding>,
    bandplan: Bandplan,
    /// "built-in" or the `--bandplan` file name, shown with validation results.
    bandplan_source: String,
    report: Report,
    detected_format: Option<String>,
}

/// Runs the command and returns the process exit status.
pub fn run(cli: Cli) -> u8 {
    // A hook for the integration tests to check the "internal error" path (exit status 70).
    // Debug builds only, so release binaries never contain it.
    #[cfg(debug_assertions)]
    if std::env::var_os("PLUNGLE_TEST_PANIC").is_some() {
        #[allow(clippy::panic)]
        {
            panic!("test panic requested by PLUNGLE_TEST_PANIC");
        }
    }

    let global = &cli.global;
    let style = Style::for_stderr(global.color);
    let view = View {
        quiet: global.quiet,
        verbose: global.verbose,
    };

    if matches!(cli.command, Command::Models) {
        return match models(global.diagnostics) {
            Ok(()) => 0,
            Err(error) => {
                write_stderr(&format_cli_error(&error, style));
                1
            }
        };
    }

    let mut ctx = Context {
        encoding: global.encoding,
        bandplan: Bandplan::default_us(),
        bandplan_source: "built-in".to_string(),
        report: Report::new(),
        detected_format: None,
    };

    // A bad --bandplan stops everything: its diagnostics are the whole result.
    let result = match ctx.load_bandplan(global.bandplan.as_deref()) {
        Ok(true) => ctx.run_command(&cli.command),
        Ok(false) => Ok(None),
        Err(error) => Err(error),
    };

    finish(&ctx, &cli, result, view, style)
}

impl Context {
    /// Loads `--bandplan` if given. Returns `Ok(false)` if the file was rejected (its
    /// diagnostics are in the report).
    fn load_bandplan(&mut self, path: Option<&Path>) -> Result<bool, CliError> {
        let Some(path) = path else {
            return Ok(true);
        };
        let bytes = std::fs::read(path).map_err(|e| {
            CliError::io("read the bandplan file", path, &e)
                .help("Check the path given to --bandplan.")
        })?;
        let name = path.display().to_string();
        let mut diags = Diagnostics::new();
        let parsed = Bandplan::parse(&name, &bytes, &mut diags);
        self.report.add(diags);
        match parsed {
            Ok(bandplan) => {
                self.bandplan = bandplan;
                self.bandplan_source = name;
                Ok(true)
            }
            Err(fatal) => {
                self.report.add(Diagnostics::from(vec![*fatal.0]));
                Ok(false)
            }
        }
    }

    fn run_command(&mut self, command: &Command) -> CommandResult {
        match command {
            // Handled before a context exists.
            Command::Models => Ok(None),
            Command::Parse {
                format,
                input,
                output,
                force,
            } => self.parse(format, input, output.as_deref(), *force),
            Command::Generate {
                format,
                input,
                output,
                force,
            } => self.generate(format, input, output, *force),
            Command::Convert {
                from,
                to,
                input,
                output,
                force,
            } => self.convert(from, to, input, output, *force),
            Command::Validate {
                target,
                from,
                input,
            } => self.validate(target.as_deref(), from, input),
        }
    }

    // --- Steps ---------------------------------------------------------------------------

    /// Reads the input from disk and builds a package (unpacking zips).
    fn load_package(&mut self, path: &Path) -> Result<Option<FileSet>, CliError> {
        let files = input::read_input(path)?;
        let outcome = ops::load_files(files);
        self.report.add(outcome.diagnostics);
        Ok(outcome.value)
    }

    /// Loads the input and reads the codeplug from it. `format` is a format id or "auto".
    fn import(&mut self, format: &str, path: &Path) -> Result<Option<Imported>, CliError> {
        let Some(files) = self.load_package(path)? else {
            return Ok(None);
        };
        let format = normalize_format(format);
        let auto = format == "auto";
        let options = ImportOptions {
            format: if auto { None } else { Some(format) },
            encoding: self.encoding,
        };
        let outcome = ops::import(&files, &options, &self.bandplan);
        self.report.add(outcome.diagnostics);
        if auto && let Some(imported) = &outcome.value {
            self.detected_format = Some(format_label(&imported.format));
        }
        Ok(outcome.value)
    }

    /// Generates the output for `target`.
    fn export(&mut self, codeplug: &Codeplug, target: &str) -> Option<Output> {
        let outcome = ops::export(codeplug, target);
        self.report.add(outcome.diagnostics);
        outcome.value
    }

    // --- Commands ------------------------------------------------------------------------

    fn parse(
        &mut self,
        format: &str,
        input: &Path,
        destination: Option<&Path>,
        force: bool,
    ) -> CommandResult {
        if let Some(path) = destination {
            output::check_destination(path, force)?;
        }
        let Some(imported) = self.import(format, input)? else {
            return Ok(None);
        };
        let bytes = json::write(&imported.codeplug)?;
        let place = match destination {
            Some(path) => {
                output::write_file(path, &bytes)?;
                path.display().to_string()
            }
            None => {
                output::write_stdout(&bytes)?;
                "stdout".to_string()
            }
        };
        Ok(Some(wrote(&imported, &place)))
    }

    fn generate(
        &mut self,
        format: &str,
        input: &Path,
        destination: &Path,
        force: bool,
    ) -> CommandResult {
        let target = normalize_format(format);
        output::check_destination(destination, force)?;
        let Some(imported) = self.import(PLUNGLE_JSON, input)? else {
            return Ok(None);
        };
        self.export_to(&imported, &target, destination, force)
    }

    fn convert(
        &mut self,
        from: &str,
        to: &str,
        input: &Path,
        destination: &Path,
        force: bool,
    ) -> CommandResult {
        let target = normalize_format(to);
        output::check_destination(destination, force)?;
        let Some(imported) = self.import(from, input)? else {
            return Ok(None);
        };
        self.export_to(&imported, &target, destination, force)
    }

    /// Generates `target` from the imported codeplug and writes it. Output is written even when
    /// there are errors (the user may want to inspect it); the summary says so.
    fn export_to(
        &mut self,
        imported: &Imported,
        target: &str,
        destination: &Path,
        force: bool,
    ) -> CommandResult {
        let Some(generated) = self.export(&imported.codeplug, target) else {
            return Ok(None);
        };
        let place = output::write_output(&generated, target, destination, force)?;
        // The counts are of the input: the target may hold fewer items (each one left out is a
        // diagnostic above), so don't claim they were all written.
        Ok(Some(Done {
            text: format!(
                "read {}; wrote the {target} package to {place}",
                report::describe_items(&imported.counts)
            ),
            wrote_output: true,
        }))
    }

    fn validate(&mut self, target: Option<&str>, from: &str, input: &Path) -> CommandResult {
        let Some(imported) = self.import(from, input)? else {
            return Ok(None);
        };
        let mut against = String::new();
        if let Some(target) = target {
            let target = normalize_format(target);
            let outcome = ops::validate(&imported.codeplug, Some(&target), &self.bandplan);
            let completed = outcome.value.is_some();
            self.report.add(outcome.diagnostics);
            if !completed {
                return Ok(None);
            }
            against = format!(" and the limits of {target}");
        }
        Ok(Some(Done {
            text: format!(
                "checked {} against bandplan \"{}\" ({}){against}",
                report::describe_items(&imported.counts),
                self.bandplan.name,
                self.bandplan_source,
            ),
            wrote_output: false,
        }))
    }
}

fn wrote(imported: &Imported, place: &str) -> Done {
    Done {
        text: format!(
            "wrote {} to {place}",
            report::describe_items(&imported.counts)
        ),
        wrote_output: true,
    }
}

/// Format names are not case sensitive ("OpenGD77_RT3S" works).
fn normalize_format(format: &str) -> String {
    format.trim().to_lowercase()
}

/// "opengd77_rt3s (OpenGD77 CPS)" for messages.
fn format_label(id: &str) -> String {
    match drivers::find(id) {
        Some(driver) => format!("{id} ({})", driver.info().name),
        None => id.to_string(),
    }
}

// --- Finishing -----------------------------------------------------------------------------

/// Prints the diagnostics and summary, and decides the exit status.
fn finish(ctx: &Context, cli: &Cli, result: CommandResult, view: View, style: Style) -> u8 {
    let global = &cli.global;
    let diagnostics = ctx.report.diagnostics();
    let mut counts = report::SeverityCounts::of(diagnostics);
    // A command-line error (unreadable file, unwritable folder) counts as an error too.
    if result.is_err() {
        counts.errors += 1;
    }
    let code = report::exit_code(counts, global.deny_warnings);

    // What the command did, for the summary line.
    let action = match &result {
        Ok(Some(done)) => {
            let mut text = done.text.clone();
            if done.wrote_output && counts.errors > 0 {
                text.push_str(" (the output has errors: check it carefully before using it)");
            }
            text
        }
        Ok(None) => "nothing was written".to_string(),
        Err(_) => "stopped by the error above".to_string(),
    };
    let action = if code == 1 && counts.errors == 0 {
        format!("{action} (failing because of --deny-warnings)")
    } else {
        action
    };

    match global.diagnostics {
        DiagnosticsMode::Human => {
            let mut text = String::new();
            if let (Some(format), false) = (&ctx.detected_format, global.quiet) {
                text.push_str(&format!("plungle: detected format {format}\n"));
            }
            text.push_str(&report::render_human(diagnostics, view, style));
            if let Err(error) = &result {
                text.push_str(&format_cli_error(error, style));
            }
            if !global.quiet {
                text.push_str(&format!(
                    "plungle: {} — {action}\n",
                    report::describe_severities(counts)
                ));
            }
            write_stderr(&text);
        }
        DiagnosticsMode::Json => {
            let error_text = result.as_ref().err().map(|e| e.message.as_str());
            let summary = match &result {
                Ok(Some(_)) => Some(action.as_str()),
                _ => None,
            };
            // `-q` keeps only errors, as in the human view.
            let listed: Vec<&Diagnostic> = diagnostics
                .iter()
                .filter(|d| !global.quiet || d.severity == plungle_core::Severity::Error)
                .collect();
            let document = report::JsonReport {
                plungle_version: plungle_core::VERSION,
                command: cli.command.name(),
                success: code == 0,
                exit_code: code,
                summary,
                error: error_text,
                detected_format: ctx.detected_format.as_deref(),
                counts,
                diagnostics: listed,
            };
            let mut text = serde_json::to_string_pretty(&document)
                .unwrap_or_else(|e| format!("{{\"error\": \"could not format report: {e}\"}}"));
            text.push('\n');
            // stdout is for data: if the codeplug itself is going to stdout, the report moves
            // to stderr so the two never mix.
            if cli.command.writes_data_to_stdout() {
                write_stderr(&text);
            } else if let Err(error) = output::write_stdout(text.as_bytes()) {
                write_stderr(&format_cli_error(&error, style));
            }
        }
    }
    code
}

fn format_cli_error(error: &CliError, style: Style) -> String {
    let mut text = format!("{} {}\n", style.error("error:"), error.message);
    if let Some(help) = &error.help {
        text.push_str(&format!(
            "  {} {}\n",
            style.help_label(),
            help.replace('\n', "\n        ")
        ));
    }
    text
}

/// Writes to stderr, ignoring failures (nothing sensible can be done if stderr is closed).
fn write_stderr(text: &str) {
    use std::io::Write;
    let _ = std::io::stderr().write_all(text.as_bytes());
}

// --- models --------------------------------------------------------------------------------

/// One format in the `models` listing.
#[derive(Serialize)]
struct ModelEntry<'a> {
    id: &'a str,
    name: &'a str,
    cps: &'a str,
    radios: &'a [&'a str],
    can_parse: bool,
    can_generate: bool,
    files: &'a [&'a str],
    #[serde(skip_serializing_if = "Option::is_none")]
    limits: Option<&'a Limits>,
}

impl<'a> ModelEntry<'a> {
    fn plungle_json() -> Self {
        ModelEntry {
            id: PLUNGLE_JSON,
            name: "plungle JSON (the shared format)",
            cps: "",
            radios: &[],
            can_parse: true,
            can_generate: true,
            files: &[],
            limits: None,
        }
    }

    fn from_driver(info: &'a DriverInfo) -> Self {
        ModelEntry {
            id: info.id,
            name: info.name,
            cps: info.cps,
            radios: info.radios,
            can_parse: info.can_parse,
            can_generate: info.can_generate,
            files: info.files,
            limits: Some(&info.limits),
        }
    }
}

/// Prints the supported formats on stdout (it is the command's data).
fn models(mode: DiagnosticsMode) -> Result<(), CliError> {
    let mut entries = vec![ModelEntry::plungle_json()];
    entries.extend(
        drivers::all()
            .iter()
            .map(|d| ModelEntry::from_driver(d.info())),
    );

    let text = match mode {
        DiagnosticsMode::Json => {
            let mut json = serde_json::to_string_pretty(&entries)
                .map_err(|e| CliError::new(format!("could not format the list: {e}")))?;
            json.push('\n');
            json
        }
        DiagnosticsMode::Human => {
            let mut text = String::from(
                "Formats (use these names with parse, generate, convert, and validate):\n",
            );
            for entry in &entries {
                text.push('\n');
                text.push_str(&describe_model(entry));
            }
            text
        }
    };
    output::write_stdout(text.as_bytes())
}

fn describe_model(entry: &ModelEntry) -> String {
    let can = match (entry.can_parse, entry.can_generate) {
        (true, true) => "read (parse) and write (generate)",
        (true, false) => "read (parse) only",
        (false, true) => "write (generate) only",
        (false, false) => "nothing yet",
    };
    let mut text = format!("{}  {}\n", entry.id, entry.name);
    if !entry.cps.is_empty() {
        text.push_str(&format!("    CPS:    {}\n", entry.cps));
    }
    if !entry.radios.is_empty() {
        text.push_str(&format!("    Radios: {}\n", entry.radios.join(", ")));
    }
    text.push_str(&format!("    Can:    {can}\n"));
    if !entry.files.is_empty() {
        text.push_str(&format!("    Files:  {}\n", entry.files.join(", ")));
    }
    text
}
