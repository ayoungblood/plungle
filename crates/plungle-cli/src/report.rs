//! Collecting diagnostics and presenting them: human text on stderr or one JSON document.

use std::collections::HashSet;
use std::io::IsTerminal;
use std::path::Path;

use plungle_core::model::Counts;
use plungle_core::{Code, Diagnostic, Diagnostics, Severity};
use serde::Serialize;

use crate::cli::ColorMode;

/// How many times one code is shown before the rest are collapsed into "... and N more".
const MAX_REPEATS: usize = 10;

/// Diagnostics gathered over all the steps of one command.
#[derive(Default)]
pub struct Report {
    diagnostics: Diagnostics,
    /// Debug text of every diagnostic added by an earlier step (see [`Report::add`]).
    seen: HashSet<String>,
}

impl Report {
    pub fn new() -> Self {
        Report::default()
    }

    /// Adds the diagnostics of one step (loading, importing, exporting, ...).
    ///
    /// Steps can report the same thing twice (for example generic validation runs when a
    /// codeplug is imported and again when it is checked against a target), so a diagnostic
    /// identical to one from an *earlier* step is dropped; repeats within a step are kept.
    pub fn add(&mut self, diagnostics: Diagnostics) {
        let mut keys = Vec::new();
        for diagnostic in diagnostics {
            let key = format!("{diagnostic:?}");
            if self.seen.contains(&key) {
                continue;
            }
            keys.push(key);
            self.diagnostics.push(diagnostic);
        }
        self.seen.extend(keys);
    }

    /// Like [`Report::add`], for diagnostics about one of several inputs: each is located in
    /// that input, so the user can tell which one it came from ("a.zip/Channels.csv:3").
    pub fn add_for_input(&mut self, diagnostics: Diagnostics, input: &Path) {
        let label = input.display().to_string();
        // A single file is named by its base name in diagnostics; show the path the user typed.
        let single_file = !input.is_dir() && !label.to_lowercase().ends_with(".zip");
        let base = input.file_name().map(|n| n.to_string_lossy().into_owned());
        let located: Vec<Diagnostic> = diagnostics
            .into_iter()
            .map(|mut d| {
                d.location.file = Some(match d.location.file.take() {
                    None => label.clone(),
                    Some(file) if single_file && Some(&file) == base.as_ref() => label.clone(),
                    Some(file) => format!("{label}/{file}"),
                });
                d
            })
            .collect();
        self.add(Diagnostics::from(located));
    }

    pub fn diagnostics(&self) -> &Diagnostics {
        &self.diagnostics
    }
}

/// Number of diagnostics of each severity.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct SeverityCounts {
    pub errors: usize,
    pub warnings: usize,
    pub info: usize,
}

impl SeverityCounts {
    pub fn of(diagnostics: &Diagnostics) -> Self {
        SeverityCounts {
            errors: diagnostics.count(Severity::Error),
            warnings: diagnostics.count(Severity::Warning),
            info: diagnostics.count(Severity::Info),
        }
    }
}

/// The exit status for a finished command: 0 for success, 1 for errors (or, with
/// `--deny-warnings`, warnings).
pub fn exit_code(counts: SeverityCounts, deny_warnings: bool) -> u8 {
    if counts.errors > 0 || (deny_warnings && counts.warnings > 0) {
        1
    } else {
        0
    }
}

/// ANSI colors, applied by hand. Disabled when stderr is not a terminal.
#[derive(Debug, Clone, Copy)]
pub struct Style {
    enabled: bool,
}

impl Style {
    #[cfg(test)]
    pub fn plain() -> Self {
        Style { enabled: false }
    }

    /// Decides whether to color messages written to stderr. `--color auto` uses color only on a
    /// terminal and respects the NO_COLOR convention (https://no-color.org).
    pub fn for_stderr(mode: ColorMode) -> Self {
        let enabled = match mode {
            ColorMode::Always => true,
            ColorMode::Never => false,
            ColorMode::Auto => {
                let no_color = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
                let dumb = std::env::var("TERM").is_ok_and(|t| t == "dumb");
                std::io::stderr().is_terminal() && !no_color && !dumb
            }
        };
        Style { enabled }
    }

    fn paint(&self, ansi: &str, text: &str) -> String {
        if self.enabled {
            format!("\x1b[{ansi}m{text}\x1b[0m")
        } else {
            text.to_string()
        }
    }

    fn severity(&self, severity: Severity, text: &str) -> String {
        match severity {
            Severity::Error => self.paint("1;31", text), // bold red
            Severity::Warning => self.paint("33", text), // yellow
            Severity::Info => self.paint("36", text),    // cyan
        }
    }

    fn help(&self, text: &str) -> String {
        self.paint("32", text) // green
    }

    pub fn error(&self, text: &str) -> String {
        self.severity(Severity::Error, text)
    }

    pub fn help_label(&self) -> String {
        self.help("help:")
    }
}

/// What the user asked to see.
#[derive(Debug, Clone, Copy)]
pub struct View {
    /// `-q`: only errors.
    pub quiet: bool,
    /// `-v`: info diagnostics too, and no collapsing of repeats.
    pub verbose: u8,
}

/// Renders diagnostics for a person: errors first, then warnings, then (with `-v`) info.
/// Each is `error[P0004] Channels.csv:12 [Power]: message (before → after)` with its help text
/// on the next line.
pub fn render_human(diagnostics: &Diagnostics, view: View, style: Style) -> String {
    let mut out = String::new();
    for severity in [Severity::Error, Severity::Warning, Severity::Info] {
        let shown = match severity {
            Severity::Error => true,
            Severity::Warning => !view.quiet,
            Severity::Info => !view.quiet && view.verbose > 0,
        };
        if !shown {
            continue;
        }
        // (code, how many shown, how many hidden), in order of first appearance.
        let mut tally: Vec<(Code, usize, usize)> = Vec::new();
        for diagnostic in diagnostics.iter().filter(|d| d.severity == severity) {
            let position = match tally
                .iter()
                .position(|(code, _, _)| *code == diagnostic.code)
            {
                Some(position) => position,
                None => {
                    tally.push((diagnostic.code, 0, 0));
                    tally.len() - 1
                }
            };
            let Some(entry) = tally.get_mut(position) else {
                continue;
            };
            if view.verbose == 0 && entry.1 >= MAX_REPEATS {
                entry.2 += 1;
                continue;
            }
            entry.1 += 1;
            render_one(&mut out, diagnostic, style);
        }
        for (code, _, hidden) in tally.iter().filter(|(_, _, hidden)| *hidden > 0) {
            out.push_str(&format!(
                "  ... and {hidden} more {code} (use -v to show all)\n"
            ));
        }
    }
    out
}

fn render_one(out: &mut String, diagnostic: &Diagnostic, style: Style) {
    // `Display` gives "error[P0004] <location>: <message> (before → after)". Color only the
    // leading "error[P0004]" part.
    let text = diagnostic.to_string();
    let label = format!("{}[{}]", diagnostic.severity, diagnostic.code);
    match text.strip_prefix(&label) {
        Some(rest) => {
            out.push_str(&style.severity(diagnostic.severity, &label));
            out.push_str(rest);
        }
        None => out.push_str(&text),
    }
    out.push('\n');
    if let Some(help) = &diagnostic.help {
        // Indent continuation lines so multi-line help stays under its diagnostic.
        let help = help.replace('\n', "\n        ");
        out.push_str(&format!("  {} {help}\n", style.help_label()));
    }
}

/// "2 errors, 5 warnings, 3 info", or "no problems".
pub fn describe_severities(counts: SeverityCounts) -> String {
    let mut parts = Vec::new();
    if counts.errors > 0 {
        parts.push(plural(counts.errors, "error", "errors"));
    }
    if counts.warnings > 0 {
        parts.push(plural(counts.warnings, "warning", "warnings"));
    }
    if counts.info > 0 {
        parts.push(format!("{} info", counts.info));
    }
    if parts.is_empty() {
        "no problems".to_string()
    } else {
        parts.join(", ")
    }
}

/// "18 channels, 3 zones", or "an empty codeplug".
pub fn describe_items(counts: &Counts) -> String {
    let items = [
        (counts.channels, "channel", "channels"),
        (counts.zones, "zone", "zones"),
        (counts.scan_lists, "scan list", "scan lists"),
        (counts.talkgroups, "talkgroup", "talkgroups"),
        (counts.talkgroup_lists, "talkgroup list", "talkgroup lists"),
        (counts.radio_ids, "radio ID", "radio IDs"),
    ];
    let parts: Vec<String> = items
        .iter()
        .filter(|(n, _, _)| *n > 0)
        .map(|(n, one, many)| plural(*n, one, many))
        .collect();
    if parts.is_empty() {
        "an empty codeplug".to_string()
    } else {
        parts.join(", ")
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The document printed by `--diagnostics json`.
#[derive(Serialize)]
pub struct JsonReport<'a> {
    pub plungle_version: &'static str,
    pub command: &'a str,
    /// True when the exit status is 0.
    pub success: bool,
    pub exit_code: u8,
    /// What the command did ("wrote 18 channels to out/"), if it got that far.
    pub summary: Option<&'a str>,
    /// A command-line problem (missing file, unwritable folder), if one stopped the command.
    pub error: Option<&'a str>,
    pub detected_format: Option<&'a str>,
    pub counts: SeverityCounts,
    pub diagnostics: Vec<&'a Diagnostic>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn warning(line: u64) -> Diagnostic {
        Diagnostic::new(Code::InvalidValue, "bad power")
            .file("Channels.csv")
            .line(line)
            .column("Power")
            .change("9000", "default")
            .help("Use a listed power level.")
    }

    #[test]
    fn renders_location_change_and_help() {
        let diags = Diagnostics::from(vec![warning(12)]);
        let view = View {
            quiet: false,
            verbose: 0,
        };
        let text = render_human(&diags, view, Style::plain());
        assert_eq!(
            text,
            "warning[P0004] Channels.csv:12 [Power]: bad power (9000 → default)\n  help: Use a listed power level.\n"
        );
    }

    #[test]
    fn errors_come_first_and_info_needs_verbose() {
        let diags = Diagnostics::from(vec![
            warning(1),
            Diagnostic::new(Code::EncodingDetected, "utf-8"),
            Diagnostic::new(Code::RecordSkipped, "skipped"),
        ]);
        let quiet_view = View {
            quiet: false,
            verbose: 0,
        };
        let text = render_human(&diags, quiet_view, Style::plain());
        assert!(text.starts_with("error[P0005]"));
        assert!(!text.contains("T0001"));
        let verbose_view = View {
            quiet: false,
            verbose: 1,
        };
        assert!(render_human(&diags, verbose_view, Style::plain()).contains("T0001"));
        let only_errors = View {
            quiet: true,
            verbose: 0,
        };
        let text = render_human(&diags, only_errors, Style::plain());
        assert!(text.contains("P0005") && !text.contains("P0004"));
    }

    #[test]
    fn collapses_repeats_unless_verbose() {
        let diags = Diagnostics::from((0..25).map(warning).collect::<Vec<_>>());
        let view = View {
            quiet: false,
            verbose: 0,
        };
        let text = render_human(&diags, view, Style::plain());
        assert_eq!(text.matches("warning[P0004]").count(), MAX_REPEATS);
        assert!(text.contains("... and 15 more P0004 (use -v to show all)"));
        let verbose = View {
            quiet: false,
            verbose: 1,
        };
        let text = render_human(&diags, verbose, Style::plain());
        assert_eq!(text.matches("warning[P0004]").count(), 25);
        assert!(!text.contains("more P0004"));
    }

    #[test]
    fn add_drops_repeats_from_earlier_steps_only() {
        let mut report = Report::new();
        report.add(Diagnostics::from(vec![warning(1), warning(1)]));
        assert_eq!(report.diagnostics().len(), 2);
        report.add(Diagnostics::from(vec![warning(1), warning(2)]));
        assert_eq!(report.diagnostics().len(), 3);
    }

    #[test]
    fn exit_codes() {
        let none = SeverityCounts::default();
        let warned = SeverityCounts {
            warnings: 1,
            ..none
        };
        let errored = SeverityCounts { errors: 1, ..none };
        assert_eq!(exit_code(none, true), 0);
        assert_eq!(exit_code(warned, false), 0);
        assert_eq!(exit_code(warned, true), 1);
        assert_eq!(exit_code(errored, false), 1);
    }

    #[test]
    fn summaries_read_naturally() {
        let counts = SeverityCounts {
            errors: 2,
            warnings: 5,
            info: 3,
        };
        assert_eq!(describe_severities(counts), "2 errors, 5 warnings, 3 info");
        assert_eq!(
            describe_severities(SeverityCounts::default()),
            "no problems"
        );
        let items = Counts {
            channels: 18,
            zones: 1,
            ..Counts::default()
        };
        assert_eq!(describe_items(&items), "18 channels, 1 zone");
        assert_eq!(describe_items(&Counts::default()), "an empty codeplug");
    }
}
