//! Command-line definition (the `clap` derive structs). No logic lives here.

use std::path::PathBuf;

use clap::{ArgAction, Args, Parser, Subcommand, ValueEnum};
use plungle_core::text::TextEncoding;

/// "0.2.0 (abc1234)": the version plus the git commit when known (REQUIREMENTS R-PLAT-06).
static VERSION_FULL: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(plungle_core::version_full);

/// Convert radio codeplugs between CPS export/import packages and plungle's shared format.
#[derive(Debug, Parser)]
#[command(name = "plungle", version = VERSION_FULL.as_str(), propagate_version = true)]
#[command(after_help = "\
Formats: run `plungle models` to list them. `plungle_json` is plungle's own format.
Exit codes: 0 success, 1 finished with errors (or fatal error), 2 usage error, 70 internal error.")]
pub struct Cli {
    #[command(flatten)]
    pub global: GlobalArgs,

    #[command(subcommand)]
    pub command: Command,
}

/// Options that work with every subcommand (before or after the subcommand name).
#[derive(Debug, Args)]
pub struct GlobalArgs {
    /// Use this bandplan file instead of the built-in US bandplan
    #[arg(long, global = true, value_name = "FILE")]
    pub bandplan: Option<PathBuf>,

    /// Force this text encoding for every input text file (e.g. utf-8, windows-1252)
    #[arg(long, global = true, value_name = "LABEL", value_parser = parse_encoding)]
    pub encoding: Option<TextEncoding>,

    /// How to print diagnostics: readable text on stderr, or one JSON document
    #[arg(long, global = true, value_enum, value_name = "MODE", default_value_t = DiagnosticsMode::Human)]
    pub diagnostics: DiagnosticsMode,

    /// Exit with status 1 if there are any warnings
    #[arg(long, global = true)]
    pub deny_warnings: bool,

    /// Only show errors
    #[arg(short, long, global = true, conflicts_with = "verbose")]
    pub quiet: bool,

    /// Show info diagnostics and every repeat; repeat (-vv, -vvv) for developer logging
    #[arg(short, long, global = true, action = ArgAction::Count)]
    pub verbose: u8,

    /// When to use colors in messages
    #[arg(long, global = true, value_enum, value_name = "WHEN", default_value_t = ColorMode::Auto)]
    pub color: ColorMode,
}

/// `--select`, shared by the commands that write a codeplug.
#[derive(Debug, Args)]
pub struct SelectArgs {
    /// Keep only the items a selection matches (JSON file, see docs/selection.md); repeat to
    /// apply several selections in order
    #[arg(long = "select", value_name = "FILE.json")]
    pub files: Vec<PathBuf>,
}

/// What `merge` does with an item whose name is already in the result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum OnConflict {
    /// The first codeplug's item stays; the later one is skipped
    KeepExisting,
    /// Both stay; the later one is renamed ("Name 2")
    KeepBoth,
    /// The later item's content replaces the first
    Replace,
    /// Zones and lists: one list with all the members; other items keep the existing one
    Combine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum DiagnosticsMode {
    Human,
    Json,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ColorMode {
    Auto,
    Always,
    Never,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// List the supported formats and what each can do
    Models,

    /// Read a CPS export and write it as plungle JSON
    Parse {
        /// Format of the input (see `plungle models`), or `auto` to detect it
        #[arg(value_name = "FORMAT")]
        format: String,
        /// CPS export: a folder, a single file, or a .zip
        input: PathBuf,
        /// Where to write the plungle JSON (default: print it on stdout)
        output: Option<PathBuf>,
        /// Replace the output file if it already exists
        #[arg(long)]
        force: bool,
        #[command(flatten)]
        select: SelectArgs,
    },

    /// Write a CPS import package from plungle JSON
    Generate {
        /// Target format (see `plungle models`)
        #[arg(value_name = "FORMAT")]
        format: String,
        /// plungle JSON file (or a folder/.zip containing one)
        input: PathBuf,
        /// A .zip file, or a folder (created if needed)
        output: PathBuf,
        /// Replace an existing output file, or write into a folder that already has files
        #[arg(long)]
        force: bool,
        #[command(flatten)]
        select: SelectArgs,
    },

    /// Convert a CPS export directly to another CPS's import package
    Convert {
        /// Format of the input, or `auto` to detect it
        #[arg(value_name = "FROM")]
        from: String,
        /// Target format
        #[arg(value_name = "TO")]
        to: String,
        /// CPS export: a folder, a single file, or a .zip
        input: PathBuf,
        /// A .zip file, or a folder (created if needed)
        output: PathBuf,
        /// Replace an existing output file, or write into a folder that already has files
        #[arg(long)]
        force: bool,
        #[command(flatten)]
        select: SelectArgs,
    },

    /// Combine several codeplugs (CPS exports or plungle JSON) into one plungle JSON file
    #[command(after_help = "\
Inputs are merged in order: items of later inputs are added after those of earlier ones. An item
with the same kind and name as an existing one is a conflict (identical items are merged silently).
With one input, merge just reads, checks, and rewrites it. --select applies to the merged result.")]
    Merge {
        /// What to do when an item's name is already taken
        #[arg(long, value_enum, value_name = "HOW", default_value_t = OnConflict::KeepExisting)]
        on_conflict: OnConflict,
        /// Format of every input (see `plungle models`), or `auto` to detect each one
        #[arg(long, value_name = "FORMAT", default_value = "auto")]
        from: String,
        /// Where to write the plungle JSON (default: print it on stdout)
        #[arg(short, long, value_name = "FILE")]
        output: Option<PathBuf>,
        /// Replace the output file if it already exists
        #[arg(long)]
        force: bool,
        #[command(flatten)]
        select: SelectArgs,
        /// CPS exports (folder, file, or .zip) or plungle JSON files, in merge order
        #[arg(required = true, value_name = "INPUT")]
        inputs: Vec<PathBuf>,
    },

    /// Check a codeplug for problems without writing anything
    Validate {
        /// Also check against this format's limits (name lengths, counts, modes, ...)
        #[arg(long, value_name = "FORMAT")]
        target: Option<String>,
        /// Format of the input (a CPS export or plungle JSON), or `auto`
        #[arg(long, value_name = "FORMAT", default_value = "auto")]
        from: String,
        /// CPS export or plungle JSON: a folder, a single file, or a .zip
        input: PathBuf,
    },
}

impl Command {
    /// The subcommand's name, for the JSON report.
    pub fn name(&self) -> &'static str {
        match self {
            Command::Models => "models",
            Command::Parse { .. } => "parse",
            Command::Generate { .. } => "generate",
            Command::Convert { .. } => "convert",
            Command::Validate { .. } => "validate",
            Command::Merge { .. } => "merge",
        }
    }

    /// The `--select` files, in the order given.
    pub fn select_files(&self) -> &[PathBuf] {
        match self {
            Command::Parse { select, .. }
            | Command::Generate { select, .. }
            | Command::Convert { select, .. }
            | Command::Merge { select, .. } => &select.files,
            Command::Models | Command::Validate { .. } => &[],
        }
    }

    /// True if this invocation sends codeplug data to stdout (so diagnostics must not go there).
    pub fn writes_data_to_stdout(&self) -> bool {
        matches!(
            self,
            Command::Parse { output: None, .. } | Command::Merge { output: None, .. }
        )
    }
}

/// Checks `--encoding` while clap parses arguments, so a typo is a usage error (exit 2).
fn parse_encoding(label: &str) -> Result<TextEncoding, String> {
    TextEncoding::from_label(label).ok_or_else(|| {
        format!(
            "unknown text encoding \"{label}\". Examples: utf-8, utf-16le, utf-16be, \
             windows-1252, iso-8859-1, gbk, shift_jis"
        )
    })
}
