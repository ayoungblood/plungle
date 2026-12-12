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
* If a change may affect backwards compatibility (CLI arguments, the shared JSON format, the bandplan format, generated CPS files), do not assume that backwards compatibility must be preserved. Default to making changes without regard for backwards compatibility, and inform the developer that a breaking change was made.
* Use cheaper sub-agents as appropriate, especially for implementation/verification tasks.

## Project

plungle converts radio codeplugs between CPS (customer programming software) export/import packages and a standardized, device-agnostic shared format. Its primary form is plungle-web, a statically hosted page that runs a Rust core compiled to WebAssembly entirely in the browser; a CLI (`plungle`) uses the same core. plungle relies on each CPS for import/export and does not read binary codeplugs or program radios.

* `REQUIREMENTS.md` is the specification, `PLAN.md` the design and phases, `BACKLOG.md` the work outside the plan (new drivers, editors, bulk tools). Raise conflicts with the requirements instead of silently diverging; don't implement backlog items until they're promoted.
* The core is being rewritten from scratch. The legacy crate (`src/` now, `legacy/` after Phase 2) is reference material and a test oracle: read its driver comments and logic to understand CPS formats, but write new, clean code rather than copying it. Don't modify legacy code.
* Treat format knowledge as research data: distinguish what was verified (CPS imported the generated files; checked on the radio) from what is inferred (from exports, manuals, or other tools), and record the CPS version and radio firmware alongside any format finding in `CONTINUITY.md`.
* Generated packages must be accepted by the target CPS as-is: column names and order, quoting, line endings, encoding, and value spellings exactly as in a real export. The source of truth is `fixtures/`, not documentation.
* Codeplugs configure transmitters. Never silently change frequencies, offsets, tones, power, or TX permission; prefer the safest representable value and report every change as a diagnostic.
* Fixtures in `fixtures/<radio>/` are real CPS exports. Do not edit them; add new ones with the CPS version noted.
* Every user-visible problem is a diagnostic with a code, severity, location, and help text, documented in `docs/diagnostics.md`. Write messages for a radio operator, not a programmer.
* Update user docs (`README.md`, `docs/`, `docs/radios/<id>.md`) when driver capabilities, formats, or usage change.

## Tech Stack

* Cargo workspace (edition 2024, latest stable Rust): `crates/plungle-core` (all logic; no file system, printing, global state, or clock access), `crates/plungle-cli` (binary `plungle`), `crates/plungle-wasm` (`wasm-bindgen` bindings only). Front-end in `web/`: vanilla TypeScript + Vite, wasm in a Web Worker, static build. Layout and commands: `DEVELOPMENT.md` (created in Phase 2).
* The core must build for `wasm32-unknown-unknown`; check new dependencies for wasm compatibility (pure Rust, no OS or clock access) before adding them.
* No panics on any input: in `plungle-core`, no `unwrap`/`expect`/`panic!`/unchecked indexing outside tests (enforced by clippy lints). Return errors and diagnostics instead.
* New crates must pass `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace`; TypeScript must pass `tsc --noEmit`. Don't reformat or lint-fix the legacy crate.
* Tests must not depend on the working directory; load fixtures relative to `CARGO_MANIFEST_DIR`.
* The maintainer is learning Rust and must be able to understand every change. Prefer clear, straightforward, idiomatic Rust over clever abstractions, macros, or deep generics; comment the why, not the what; propose refactors before making them.
