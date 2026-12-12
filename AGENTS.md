# Agent Instructions - plungle

**These instructions apply to all agents working in this repository**

* Never commit, push, pull, or do anything with the version control system that will change the state of the project or files on disk. `git diff`, `git status`, and other similar read-only operations are fine.
* Keep changes compact, concise, and readable.
* Do not change any files outside of the plungle project directory.
* Make changes consistent with the existing codebase.
* If my request is ambiguous, ask a limited number of clarifying question before doing anything.
* If you make a mistake, do not apologize, just fix it and tell me what changed.
* Preplan tool calls; batch independent operations and wait for the batch to complete before interpreting results.
* Report concisely, without sacrificing accuracy or clarity.
* Update `CONTINUITY.md` when you discover, apply, or verify non-obvious domain knowledge, implementation decisions, validation data, or gotchas that would benefit future sessions. Keep entries concise and organized under the appropriate section.
* If a change may affect backwards compatibility (CLI arguments, the intermediary JSON/ODS format, generated CPS files), do not assume that backwards compatibility must be preserved. Default to making changes without regard for backwards compatibility, and inform the developer that a breaking change was made.
* Use cheaper sub-agents as appropriate, especially for implementation/verification tasks.

## Project

plungle is a command-line tool that converts radio codeplugs between radio-specific CPS (customer programming software) export/import packages and a standardized, device-agnostic intermediary format. A codeplug is parsed from one CPS export (`plungle parse <model> <input> <output>`), optionally filtered, merged, and validated, then generated as an import package for another CPS (`plungle generate <model> <input> <output>`). plungle relies on each CPS for import/export and does not read or write binary codeplugs or program radios directly.

* Each supported CPS format is a "driver" in `src/radios/<model>.rs` exposing `read`, `write`, and `get_props`, registered in `src/radios/mod.rs`. Driver names describe the CPS/export format (`anytone_x78`, `chirp_generic`), not necessarily a single radio.
* Treat format knowledge as research data: distinguish what was verified (CPS imported the generated files; checked on the radio) from what is inferred (from exports, manuals, or other tools), and record the CPS version and radio firmware alongside any format finding, since exports change between CPS versions.
* Generated files must be accepted by the target CPS as-is: match column names and order, quoting, line endings (CRLF), and value spellings exactly. The source of truth is a real CPS export in `fixtures/`, not the documentation.
* Codeplugs configure transmitters. Never silently change frequencies, offsets, tones, power, or TX permission during conversion; when a value can't be represented on the target, keep the safest behavior (e.g., RX only, lower power) and report it as a validation complaint or warning.
* Fixtures in `fixtures/<radio>/` are real CPS exports (plus the native CPS file they came from). Do not edit existing fixtures; add new ones with the CPS version noted.
* User-facing documentation lives in `README.md` and `docs/` (`docs/radios/<model>.md` per driver). Update it when driver capabilities, limitations, or CLI usage change.

## Tech Stack

* `REQUIREMENTS.md` is the specification. Behavior that conflicts with it should be raised, not silently changed.
* Single Rust crate (edition 2024), CLI built with `clap` (derive). Key dependencies: `csv`, `serde`/`serde_json` (intermediary format), `spreadsheet-ods` (ODS intermediary format), `termcolor`. `build.rs` embeds the git SHA/branch in the version string.
* Cross-platform: macOS (primary development platform), Linux, and Windows. Use `PathBuf`/`Path` APIs, never hard-coded separators.
* Tests: `cargo test` (unit tests) plus shell scripts in `tests/` that run the binary against `fixtures/` (`dump.sh` parses every fixture; `roundtrip.sh` converts A → B → A and diffs against the original export; `compare.sh` parse → generate per driver). Run `cargo build` and `cargo test` after every change, and the relevant fixture round trip after changing a driver.
* The existing code is not `cargo fmt`-formatted and has many `cargo clippy` warnings. Do not reformat or fix unrelated code in passing; keep the diff to the change at hand. New or changed code should not add clippy warnings.
* The maintainer is learning Rust and must be able to understand every change. Prefer clear, straightforward, idiomatic Rust over clever abstractions, generic frameworks, or large refactors; propose refactors before making them.
* All diagnostic output goes to stderr through `uprintln!` (respecting `--quiet`, `--verbose`, `--color`, and `THEME`); stdout is reserved for codeplug data.
