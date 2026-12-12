//! plungle command-line interface.
//!
//! The CLI only gathers input, calls `plungle_core::ops`, writes output, and shows diagnostics.
//! Layout: `cli` (arguments), `commands` (the subcommands), `input`/`output` (disk access),
//! `report` (diagnostic rendering), `logger` (developer logging), `error` (command-line errors).

mod cli;
mod commands;
mod error;
mod input;
mod logger;
mod output;
mod report;

use std::io::Write;
use std::process::ExitCode;

use clap::Parser;

/// Where to report bugs.
const ISSUES_URL: &str = "https://github.com/ayoungblood/plungle/issues";

/// Exit status for an internal error (a bug in plungle), from sysexits.h `EX_SOFTWARE`.
const EXIT_INTERNAL_ERROR: i32 = 70;

fn main() -> ExitCode {
    install_panic_hook();
    // clap prints usage errors itself and exits with status 2.
    let cli = cli::Cli::parse();
    logger::init(cli.global.verbose, cli.global.quiet);
    ExitCode::from(commands::run(cli))
}

/// A panic is a plungle bug, not a user error: say so, give what is needed for a bug report
/// (never any codeplug contents), and exit with status 70.
fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let message = if let Some(text) = info.payload().downcast_ref::<&str>() {
            (*text).to_string()
        } else if let Some(text) = info.payload().downcast_ref::<String>() {
            text.clone()
        } else {
            "(no message)".to_string()
        };
        let place = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_else(|| "unknown location".to_string());
        let text = format!(
            "plungle hit an internal error (a bug in plungle, not a problem with your files).\n\
             \n\
             \x20 version: plungle {version}\n\
             \x20 where:   {place}\n\
             \x20 message: {message}\n\
             \n\
             Please report it at {ISSUES_URL}\n\
             and include the version, the command you ran, and the details above. Do not post your\n\
             codeplug unless you are comfortable sharing it.\n",
            version = plungle_core::version_full(),
        );
        let _ = std::io::stderr().write_all(text.as_bytes());
        std::process::exit(EXIT_INTERNAL_ERROR);
    }));
}
