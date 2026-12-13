//! plungle-core: the conversion engine shared by the plungle CLI and web front-end.
//!
//! This crate does no I/O: it reads and writes in-memory packages ([`package::FileSet`]),
//! never prints, never reads the clock, and never panics on any input. Every problem is returned
//! as a [`diagnostics::Diagnostic`]. Start with [`ops`], which has the high-level operations.

pub mod archive;
pub mod bandplan;
pub mod diagnostics;
pub mod drivers;
pub mod edit;
pub mod json;
pub mod merge;
pub mod model;
pub mod ops;
pub mod package;
pub mod select;
pub mod text;
pub mod validate;
pub mod values;

pub use diagnostics::{Code, Diagnostic, Diagnostics, Fatal, Outcome, Severity};

/// The plungle version (from Cargo.toml).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The git commit the build came from, if it was built from a git checkout.
pub const GIT_SHA: Option<&str> = option_env!("PLUNGLE_GIT_SHA");

/// The version for display: "0.2.0 (abc1234)" when the commit is known, else "0.2.0".
pub fn version_full() -> String {
    match GIT_SHA {
        Some(sha) => format!("{VERSION} ({sha})"),
        None => VERSION.to_string(),
    }
}
