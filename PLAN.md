# PLAN.md - plungle

Implementation plan and design rationale for [REQUIREMENTS.md](REQUIREMENTS.md). Format knowledge and findings live in [CONTINUITY.md](CONTINUITY.md); outstanding work beyond this plan lives in [BACKLOG.md](BACKLOG.md).

## Approach

plungle becomes **plungle-web**: a statically hosted web page that converts codeplugs between CPS export packages and plungle's shared format entirely in the browser, with the conversion engine written in Rust and compiled to WebAssembly. The command-line tool stays, as a thin front-end over the same engine.

The existing code (`src/`, called *legacy* below) is not rewritten in place. It is moved aside unchanged and used as **reference material**: its driver comments and logic are the best documentation of the CPS formats we have, and its outputs are a test oracle while porting. The new core is written from scratch with in-memory I/O, explicit encodings, strong types, and structured diagnostics, because retrofitting those into the legacy code (file I/O in every driver, `Opt` threaded everywhere, 354 `unwrap()`s, printing instead of returning errors) would touch nearly every line anyway.

The riskiest unknowns (does every dependency run under `wasm32-unknown-unknown`, how big is the module, do folder upload and zip download work across browsers) are retired first by a small spike, before the rewrite starts.

## Architecture

```
            web/ (TypeScript + Vite, static)                plungle-cli (native binary `plungle`)
   upload (files / folder / zip) · review · download       args · directories/zips on disk · exit codes
                     │  Web Worker                                     │
              plungle-wasm (wasm-bindgen)                              │
           thin JS API, JSON-serializable results                      │
                     └──────────────────┬──────────────────────────────┘
                                plungle-core (no I/O, no printing, no panics)
   ┌──────────┬───────────┬──────────────┬─────────────┬──────────────┬──────────────┬───────────┐
 model    diagnostics   package       text         bandplan      drivers       formats     validate,
 (types,  (Diagnostic,  (FileSet,     (encoding    (built-in +   (trait +      (JSON)       filter,
 schema)   codes)        zip)          detect/      override)     registry)                 merge
                                       decode/encode)
```

### Workspace

| Path | Contents |
|---|---|
| `crates/plungle-core` | Library: codeplug model, diagnostics, file packages, text encoding, bandplan, drivers, JSON format, validation, selection (filter), merge. No filesystem, no stdout/stderr, no global state. |
| `crates/plungle-cli` | Binary `plungle`: `clap` CLI, reads/writes directories and zips, renders diagnostics to the terminal. |
| `crates/plungle-wasm` | `wasm-bindgen` bindings exposing a small API to JavaScript; panic hook; no logic of its own. |
| `web/` | TypeScript + Vite front-end (vanilla TS, consistent with gimcrash), runs the wasm module in a Web Worker. |
| `legacy/` | The current crate, moved unchanged, excluded from the workspace, still buildable (`cargo build --manifest-path legacy/Cargo.toml`) for differential testing. Deleted once every driver is ported. |
| `fixtures/` | Real CPS exports, unchanged (one directory per CPS, each fixture with its native CPS file and a note of the CPS version). |
| `docs/` | User docs: per-driver pages, shared format, bandplan format, diagnostic codes. |

* Edition 2024, latest stable Rust. `plungle-core` sets `#![forbid(unsafe_code)]` and denies `clippy::unwrap_used`, `expect_used`, `panic`, `indexing_slicing`, `todo`, and `unimplemented` outside tests. New crates must pass `cargo fmt --check` and `cargo clippy --workspace --all-targets -- -D warnings`.
* Core dependencies are pure Rust and wasm-compatible: `serde`, `serde_json`, `encoding_rs`, `zip` (deflate only, no `time` feature), `thiserror`, `log` (facade only). Nothing may read the clock (it panics on `wasm32-unknown-unknown`); zips get a fixed timestamp. ODS support is deferred (BACKLOG.md); if it returns, `spreadsheet-ods` needs `time` with the `wasm-bindgen` feature (CONTINUITY.md).

### Core API (sketch)

```rust
pub struct FileSet { /* relative path (normalized '/', case-insensitive lookup) -> bytes */ }

pub trait Driver {
    fn info(&self) -> &DriverInfo;            // id, name, radios, CPS version, capabilities, limits, export/import instructions
    fn detect(&self, files: &FileSet) -> Detection;   // for auto-detecting the source driver
    fn parse(&self, files: &FileSet, opts: &ParseOptions, diags: &mut Diagnostics) -> Result<Codeplug, Fatal>;
    fn generate(&self, codeplug: &Codeplug, opts: &GenerateOptions, diags: &mut Diagnostics) -> Result<FileSet, Fatal>;
}

pub fn drivers() -> &'static [&'static dyn Driver];   // static registry, no HashMap of fn pointers

// High-level operations used by both front-ends; each returns its output plus every diagnostic.
pub fn import(input: Input, opts: &ImportOptions) -> Outcome<Codeplug>;     // CPS package or plungle JSON
pub fn export(codeplug: &Codeplug, target: Target, opts: &ExportOptions) -> Outcome<Output>;
pub fn validate(codeplug: &Codeplug, target: Option<DriverId>, bandplan: &Bandplan) -> Diagnostics;
```

`Output` is one file or a `FileSet`; front-ends turn a multi-file `FileSet` into a zip (R-PKG-03). The wasm API mirrors these few functions, passing bytes in and out and returning results and diagnostics as JSON-serializable structs, so the TypeScript side has typed results (types generated from Rust or maintained alongside).

## Codeplug Model

A clean redesign of `structures.rs`, informed by what the legacy drivers needed:

* **Versioned schema**: the JSON root carries `"plungle_format": <int>`. Older versions are migrated on read with an info diagnostic; newer versions are rejected with a clear error.
* **Stable IDs for references**: every channel, zone, scan list, talkgroup, talkgroup list, and radio ID has an `id` unique within its kind; references use IDs, not names. Names are display data, so a name that is duplicated, empty, or too long for a target no longer breaks references; generation makes names unique and short enough for the target and reports each change. IDs are short readable slugs (derived from the name at import) so hand-edited JSON stays legible.
* **Order** is the order of items in their list (no separate `index` field that can disagree with it); the source index is kept as provenance.
* **Strong types with validated constructors**: `Frequency` (integer Hz), `CtcssTone` (integer 0.1 Hz), `DcsCode` (octal code + polarity), `Power` (`Default` | milliwatts), `Timeout`, `ColorCode` (0-15), `Timeslot` (1/2), `DmrId` (24-bit). Parsing a CPS value into these types is where most format errors are caught.
* **Channel modes**: analog FM (wide/narrow bandwidth), AM, DMR. Mode-specific data is an enum, not two optional structs, so an FM channel cannot carry DMR fields.
* **Provenance and unknown fields**: each item may carry the source driver, file, and row, plus driver-specific extra fields the model doesn't cover (a namespaced key/value map). Extras round-trip through the same driver (improving same-CPS fidelity, R-DRV-04) and are ignored by other drivers.
* **Settings**: radio IDs (DMR ID + name) and a small set of general settings; grows as drivers need it.

## Diagnostics and Error Handling

The legacy tool prints messages as it goes and often panics on bad input. The rewrite treats every problem as **data** returned to the front-end.

* `Diagnostic { code, severity, message, location, help, changes }`:
  * `code`: stable identifier (e.g., `P0204` for parse, `V0102` for validation, `C0301` for conversion), documented in `docs/diagnostics.md` and linkable from the UI.
  * `severity`: `Error` (an item or the whole operation could not be completed), `Warning` (completed, but the result differs from the input or is probably wrong), `Info` (worth knowing, no action needed).
  * `location`: file + line + column name (for CPS input), and/or item kind + id + name + field (for the model). The UI uses it to point at the exact cell or item.
  * `help`: what the user can do about it ("Export again from CPS v3.04 with *Export All*", "Shorten the name to 16 characters or let plungle truncate it").
  * `changes`: for conversion diagnostics, the before/after value ("power 7 W → High (5 W)").
* **Three levels of failure**: a malformed *value* skips the field (default substituted, warning); a malformed *record* skips the record (error, operation continues); a missing/unreadable *package* (required file absent, undecodable, wrong driver) aborts with a `Fatal` that explains what was expected. Partial results are always returned with their diagnostics, and the UI asks before downloading a result that has errors.
* **Conversion report**: every lossy or altered value during generation (mode unsupported, tone or power remapped, name truncated, list overflow, count limit reached, reference dropped) is a diagnostic with `changes`, and the report summarizes them by kind with counts.
* **Internal errors**: a panic that slips through is caught at the wasm boundary (panic hook + error return) and shown as "plungle hit an internal error" with a copyable bug report (version, driver, step, panic message; never the codeplug contents unless the user chooses to attach it). The CLI exits with status 70 and the same text.
* **Logging** (developer-facing, separate from diagnostics): `log` macros in core; the CLI maps `-v`/`-vv`/`-vvv` to levels on stderr, the web build forwards to the browser console in debug builds only.

## Text Encoding

CPS exports are written by Windows software of varying age; their encodings are not documented and must be researched per CPS (recorded in CONTINUITY.md).

* **Input**: per file, in order: BOM (UTF-8, UTF-16 LE/BE) → strict UTF-8 → the driver's declared legacy encoding (e.g., Windows-1252, GBK) → user override. Decoding uses `encoding_rs`. Replacement characters produced while decoding are reported with their line. The detected encoding of each file is shown in the review step and recorded as provenance.
* **Output**: each driver declares, per file, encoding, BOM, line terminator (CRLF for all current CPSs), quoting style, and header row, matching what its CPS exports. Characters the target encoding cannot represent are replaced (transliterated where an obvious ASCII form exists, else `?`) and reported per item.
* plungle's own JSON is always UTF-8 without BOM.

## Bandplan

* The default bandplan is US-only (other regions are in BACKLOG.md). It is compiled into the binary from a JSON file in `plungle-core` and checked by a unit test, so loading it can't fail at run time.
* The default bandplan is validated against primary sources before release: amateur band edges against FCC 47 CFR §97.301, MURS and FRS/GMRS frequencies against 47 CFR Part 95, nominal repeater offsets against common US practice (ARRL band plans). Each band entry records its source; the review is recorded in CONTINUITY.md. Tests check structural validity (sorted, non-overlapping where required, offsets plausible) and a set of known in-band/out-of-band frequencies.
* An override is supplied by upload (web) or `--bandplan <file>` (CLI). It is parsed with diagnostics (overlapping bands, inverted ranges, bad offsets) and, if invalid, rejected with the errors shown while the default stays active. The active bandplan's name and source are shown with validation results.
* The web UI can download the default bandplan as a starting point for editing. A graphical editor is in BACKLOG.md.
* The bandplan file has a schema version like the codeplug format.

## Drivers

Each driver is a module in `plungle-core/src/drivers/` written fresh against its fixtures and the legacy driver's notes:

1. **Research note first**: per CPS file, the columns, value vocabularies, defaults, quoting, encoding, and limits, consolidated from the legacy comments, `docs/radios/*.md`, and fixtures into the driver's doc page (`docs/radios/<id>.md`) and CONTINUITY.md. Unknowns stay marked `??`.
2. **Header-located columns**: column names live in constants shared by parse and generate; columns are found by header name (not position) so older/newer CPS column sets and unknown columns are handled with diagnostics (`drivers/csv_util.rs`). Fixed-shape files could use serde row structs instead.
3. **Mapping** to/from the model with diagnostics for every unmapped or lossy value.
4. **Tests**: parse every fixture (snapshot of model JSON + diagnostics); same-driver round trip reproduces the fixture byte-for-byte for all modeled fields (unmodeled fields via extras); cross-driver round trips; differential comparison against legacy output with any intended differences listed in the test.
5. **Detection** heuristics (file names, header rows) for auto-detecting the source.

Shared code: the Anytone and Alinco CPSs are near-identical, so they share an `anytone_family` module parameterized by dialect. CSV dialect/encoding handling, value vocabularies (tones, power names), and name fitting are shared helpers.

Port order: `opengd77_rt3s` (clean format, full feature set, first vertical slice), `anytone_x78`, `chirp_generic` (Phases 4-5); then qdmr, RadioFoundry, and `ailunce_hd1` (Phase 7). `alinco_djmd5t` and `tyt_mduv390` are deprioritized to BACKLOG.md; their legacy code and fixtures stay as reference until they are ported or dropped. The `anytone_family` module is still designed with dialects in mind so Alinco can follow cheaply.

## Web UI

One page, three steps, plus settings. Everything runs locally; nothing is uploaded.

1. **Load**: drop or pick files, a folder, or a zip; or a plungle JSON file. plungle suggests the source driver (auto-detect), the user confirms or changes it and can override encodings. The page shows the selected driver's export instructions.
2. **Review**: counts (channels, zones, ...), read-only tables of the imported codeplug, and the diagnostics panel: grouped by severity and by item, filterable, each entry with location, help, and a link to its code's documentation. Validation against the bandplan appears here.
3. **Convert**: choose the target (a CPS driver or plungle JSON). The conversion report lists every change and problem before download. Single file → direct download; multiple files → one zip (`<codeplug>-<driver>.zip`) containing the driver's import instructions as a README.

* Settings: bandplan override (upload, reset, download default), default encodings, and the theme.
* Conversion runs in a Web Worker so large codeplugs don't freeze the page; the wasm module is loaded lazily and cached by the browser.
* Diagnostics and the conversion report can be downloaded as text/CSV for bug reports.
* A persistent notice states that the user must verify the codeplug and their license privileges.
* Static build (`npm run build` → `web/dist/`), hosted on GitHub Pages via GitHub Actions; works from a sub-path.

## CLI

* `plungle models` (list drivers and capabilities), `parse`, `generate`, `convert` (CPS → CPS in one step), `validate`, `merge`.
* Input: directory, zip, or single file. Output: directory or zip for multi-file packages (chosen by `.zip` extension), file or stdout for JSON.
* `--bandplan`, `--encoding <file-glob>=<encoding>`, `--format`, `--diagnostics <human|json>`, `--deny-warnings`, `-q`, `-v`. No `--filter`: filtering is redesigned for the web UI (below).
* Exit codes: 0 success, 1 completed with errors, 2 usage error, 70 internal error. With `--deny-warnings`, warnings also exit 1.

## Filtering and Selection

The legacy text filter syntax (`c:3-7;mode=DMR`) is dropped. Filtering will be driven by the web UI, so the core gets a **typed selection model** instead of a string syntax: a serializable list of criteria (item kind, position range, name pattern, mode, band, zone membership, ...) combined with AND/OR, evaluated against a codeplug to produce a set of item IDs. The same model later drives bulk edits (BACKLOG.md). Removing items through a selection reports the references it breaks. The CLI may accept a selection as a JSON file if it turns out to be useful; no text syntax is planned.

## Phases

0. **Plan** (done 2026-12-11): requirements, plan, backlog.
1. **Spike** (done 2026-12-12 in `spike/`, see `spike/FINDINGS.md`; clock panic found and fixed, sizes acceptable, real-browser checks still manual): a throwaway minimal Rust crate compiled with `wasm-pack` and loaded by a Vite page in a Web Worker that: reads a dropped folder and a zip; decodes a Windows-1252 file with `encoding_rs`; parses one OpenGD77 CSV; writes JSON, an ODS (`write_ods_buf`), and a zip back for download. Measure module size (release + `wasm-opt`), check Chrome, Firefox, and Safari. Exit criteria: no clock panic in `zip`/`spreadsheet-ods` (or a workaround), size acceptable, folder drop works. Record findings in CONTINUITY.md.
2. **Scaffold** (done 2026-12-12): move the crate to `legacy/`; create the workspace, the three crates, `web/`; lint/format/test commands; CI (fmt, clippy, tests, wasm build, web build); `DEVELOPMENT.md`.
3. **Core foundations** (done 2026-12-12; ODS dropped; property tests not yet written): model + JSON schema, diagnostics, `FileSet` + zip, encoding, bandplan (built-in + override), validation (generic + driver limits), docs for the format and diagnostic codes. Property tests for value codecs.
4. **First vertical slice** (done 2026-12-12 except the preview deployment, which needs a push to `main`; browser behavior verified only in headless Chrome): `opengd77_rt3s` driver; CLI `models`/`parse`/`generate`/`convert`/`validate`; web UI load → review → convert with diagnostics; deployed to a preview URL.
5. **Anytone and CHIRP drivers** (done 2026-12-12; both fixtures round-trip, legacy comparison in each driver doc; CPS import not yet verified, see BACKLOG.md), each with docs, fixtures, round-trip and differential tests.
6. **Selection and merge**: the selection model (Filtering and Selection) and `merge` in the core, CLI parity with legacy for the three focus drivers confirmed.
7. **More drivers**: qdmr native YAML (covers many radios, and RadioFoundry's editor format), RadioFoundry (via qdmr YAML until its native format exists; then a dedicated driver), and `ailunce_hd1` ported from legacy. Each with docs, fixtures, and tests.
8. **Polish and release**: default bandplan review against FCC sources, accessibility pass, browser matrix, fuzzing the parsers, README rewrite, GitHub Pages deployment, first public release of the web page and CLI binaries. `legacy/` stays (excluded from the workspace) until the deprioritized drivers are ported or dropped.

## Risks

* **Clock access in wasm** (retired 2026-12-12): `spreadsheet-ods` → `zip` (feature `time`) calls `SystemTime::now()`, which panics on `wasm32-unknown-unknown`. Avoided by deferring ODS and keeping zip's `time` feature off; the fix if ODS returns is `time` with its `wasm-bindgen` feature.
* **Encodings unknown**: which encoding each CPS writes (and accepts) is undocumented. Mitigation: detection with user override and visible reporting; research per CPS; fixtures with non-ASCII names.
* **CPS acceptance only testable on Windows with each CPS**: generated packages can be checked against fixtures automatically, but "the CPS imports it" needs manual testing by the maintainer. Mitigation: byte-for-byte round-trip tests against real exports; a manual verification checklist per driver recorded in CONTINUITY.md.
* **Rewrite regressions**: the legacy code encodes behavior that isn't written down. Mitigation: differential tests against legacy output; intended differences listed explicitly.
* **Scope creep**: editors, bulk editing, and more drivers are all attractive. Mitigation: they live in BACKLOG.md and are promoted only after the phases above.
* **Maintainability**: the stack grows (wasm-bindgen, TypeScript, Vite, CI). Mitigation: keep `plungle-wasm` and `web/` thin; all logic in Rust; plain, well-commented code.
* **Browser support**: folder drop and the `webkitdirectory` picker differ between browsers; zip upload is the universal fallback.
* **Safety and liability**: a web page reaches less technical users. Mitigation: prominent verification notice, conservative conversions (R-CONV), errors shown before download.

## Decisions (2026-12-11)

* Web first: Rust core compiled to WebAssembly, statically hosted; the CLI stays as a second front-end over the same core.
* The core is rewritten from scratch; legacy drivers are reference material and a test oracle, not code to copy.
* Workspace: `plungle-core`, `plungle-cli`, `plungle-wasm`, `web/`; legacy kept in `legacy/` until parity.
* Front-end: vanilla TypeScript + Vite (consistent with gimcrash), wasm in a Web Worker.
* All I/O moves out of drivers into in-memory `FileSet`s; multi-file downloads are always zips.
* Default bandplan compiled in, overridable by upload or `--bandplan`.
* Explicit per-file text encoding handling.
* Structured diagnostics with stable codes, locations, and help replace printing; no panics on any input.
* Model references by stable ID; schema versioned.

## Decisions (2026-12-11, second round)

* Focus drivers: OpenGD77, Anytone, CHIRP. Alinco, TYT, and Ailunce HD1 are deprioritized to BACKLOG.md.
* Power remapping picks the nearest target level that does not exceed the source (R-CONV-03).
* Hosting: GitHub Pages (project site under the repository, deployed by GitHub Actions).
* Default bandplan: US only, validated against FCC sources.
* Filtering: the legacy text syntax is dropped; a typed selection model in the core, driven by the web UI. No `--filter` in the CLI.
* IDs are generated from names on import (readable slugs, made unique); hand editors may change them.

## Decisions (2026-12-12)

* ODS support is deferred to BACKLOG.md (not needed); JSON is the only shared-format serialization for now.
* Filtering/selection and merge stay in Phase 6.
* New Phase 7: qdmr, RadioFoundry, and Ailunce HD1 drivers; polish and release becomes Phase 8.
* Phases 2-4 proceed without waiting for the manual browser check of the spike.

## Open Questions

* None currently.
