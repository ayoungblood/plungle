//! Errors that are about the command line itself (a missing file, a folder that can't be written)
//! rather than about codeplug contents. Codeplug problems are `plungle_core` diagnostics.

use std::io;
use std::path::Path;

use plungle_core::Fatal;

/// A problem that stops the command, with an optional hint for the user.
#[derive(Debug)]
pub struct CliError {
    pub message: String,
    pub help: Option<String>,
}

impl CliError {
    pub fn new(message: impl Into<String>) -> Self {
        CliError {
            message: message.into(),
            help: None,
        }
    }

    pub fn help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into());
        self
    }

    /// "could not write out/x.csv: Permission denied (os error 13)".
    pub fn io(action: &str, path: &Path, error: &io::Error) -> Self {
        CliError::new(format!("could not {action} {}: {error}", path.display()))
    }
}

/// A fatal diagnostic from the core that has no place in the diagnostics list (for example a
/// failure while zipping the output) is shown like any other command error.
impl From<Fatal> for CliError {
    fn from(fatal: Fatal) -> Self {
        let diagnostic = fatal.0;
        let mut error = CliError::new(diagnostic.to_string());
        error.help = diagnostic.help;
        error
    }
}
