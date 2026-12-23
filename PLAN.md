# PLAN.md - plungle

Implementation plan and design rationale for [REQUIREMENTS.md](REQUIREMENTS.md). Format knowledge and findings live in [CONTINUITY.md](CONTINUITY.md); outstanding work beyond this plan lives in [BACKLOG.md](BACKLOG.md).

## Approach

plungle becomes **plungle-web**: a statically hosted web page that converts codeplugs between CPS export packages and plungle's shared format entirely in the browser, with the conversion engine written in Rust and compiled to WebAssembly. The command-line tool stays, as a thin front-end over the same engine.

The existing code (`src/`, called *legacy* below) is not rewritten in place. It is moved aside unchanged and used as **reference material**: its driver comments and logic are the best documentation of the CPS formats we have, and its outputs are a test oracle while porting. The new core is written from scratch with in-memory I/O, explicit encodings, strong types, and structured diagnostics, because retrofitting those into the legacy code (file I/O in every driver, `Opt` threaded everywhere, 354 `unwrap()`s, printing instead of returning errors) would touch nearly every line anyway.

The riskiest unknowns (does every dependency run under `wasm32-unknown-unknown`, how big is the module, do folder upload and zip download work across browsers) are retired first by a small spike, before the rewrite starts.

## Architecture

```
            web/ (TypeScript + Vite, static)                plungle-cli (native binary `plungle`)
   load (files / folder / zip) · edit · export             args · directories/zips on disk · exit codes
                     │  Web Worker                                     │
              plungle-wasm (wasm-bindgen)                              │
           thin JS API, JSON-serializable results                      │
                     └──────────────────┬──────────────────────────────┘
                                plungle-core (no I/O, no printing, no panics)
   ┌──────────┬───────────┬──────────────┬─────────────┬──────────────┬──────────────┬───────────┐
 model    diagnostics   package       text         bandplan      drivers       formats     validate,
 (types,  (Diagnostic,  (FileSet,     (encoding    (built-in +   (trait +      (JSON)       edit,
 schema)   codes)        zip)          detect/      override)     registry)                 filter, merge
                                       decode/encode)
```

### Workspace

| Path | Contents |
|---|---|
| `crates/plungle-core` | Library: codeplug model, diagnostics, file packages, text encoding, bandplan, drivers, JSON format, validation, editing (commands, undo history, field schema), selection (filter), merge. No filesystem, no stdout/stderr, no global state. |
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

Editing (Phase 6, see Codeplug Editor) adds a session that owns the working copy:

```rust
pub struct Session { /* working codeplug, bandplan, undo/redo history, check target, last view */ }

impl Session {
    pub fn new(codeplug: Codeplug, bandplan: Bandplan) -> Session;
    pub fn apply(&mut self, edit: &Edit) -> Outcome<Applied>;   // atomic; Applied: ids created
    pub fn undo(&mut self) -> bool;
    pub fn redo(&mut self) -> bool;
    pub fn validate(&self) -> Diagnostics;                     // generic + bandplan + check target limits
    pub fn view_delta(&mut self) -> ViewDelta;                 // rows changed since the last call
    pub fn codeplug(&self) -> &Codeplug;                       // for export, save, autosave
}

pub fn fields(kind: ItemKind) -> &'static [FieldInfo];      // column schema: key, label, type, options, modes
```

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

Port order: `opengd77_rt3s` (clean format, full feature set, first vertical slice), `anytone_x78`, `chirp_generic` (Phases 4-5); then qdmr, RadioFoundry, and `ailunce_hd1` (Phase 8). `alinco_djmd5t` and `tyt_mduv390` are deprioritized to BACKLOG.md; their legacy code and fixtures stay as reference until they are ported or dropped. The `anytone_family` module is still designed with dialects in mind so Alinco can follow cheaply.

## Web UI

One page: a codeplug area at the top with *Load* and *Export* tabs, the codeplug editor below it, plus settings. Everything runs locally; nothing is uploaded. (Phases 4-5 built a three-step load → review → convert page; Phase 6 replaces it with this layout.)

1. **Load tab** (top area): drop or pick files, a folder, or a zip; or a plungle JSON file; or start a new, empty codeplug. plungle suggests the source driver (auto-detect), the user confirms or changes it and can override encodings. It shows the selected driver's export instructions, the loaded files with their encodings, and the import diagnostics (collapsible once loaded). Loading replaces the working copy, after confirmation if it has unsaved changes. The area is built around a list of loaded sources (one in Phase 6) so that loading several codeplugs and merging them can be added later (BACKLOG.md).
2. **Export tab** (top area): *Save* the working copy as plungle JSON, or *Export* it: choose a target driver, see its import instructions and the conversion report, confirm if it has errors, download (the former Convert step).
3. **Editor toolbar** (between the top area and the editor, always visible once a codeplug is loaded): Undo, Redo, the "check against" target for live validation, and the autosave status.
4. **Editor**: tabs for the codeplug (Codeplug Editor below).

* Settings: bandplan override (upload, reset, download default), default encodings, saved working copy (discard), and the theme.
* Phase 7 adds merging in the Load tab and "Select matching…" and "Find and replace…" in the editor (Filtering and Selection, Merging).
* Conversion runs in a Web Worker so large codeplugs don't freeze the page; the wasm module is loaded lazily and cached by the browser.
* Diagnostics and the conversion report can be downloaded as text/CSV for bug reports.
* A persistent notice states that the user must verify the codeplug and their license privileges.
* Static build (`npm run build` → `web/dist/`), hosted on GitHub Pages via GitHub Actions; works from a sub-path.

## Codeplug Editor

A spreadsheet-like editor for the working copy, built for fast editing of large codeplugs (up to the 4000 channels Anytone allows).

### Tabs

| Tab | Contents |
|---|---|
| Channels | One row per channel: position, name, mode, RX MHz, TX MHz, offset (derived: TX − RX, editing it sets TX), power, bandwidth, RX/TX tone, squelch, timeslot, color code, talkgroup, talkgroup list, radio ID, RX only, TX permit, timeout, scan list, scan skip, zones (derived, read-only). Fields that don't apply to a row's mode are blank and not editable. |
| Zones, Scan lists | Group grid (name, member count) beside a member editor: ordered members (reorder, remove) and a filterable picker of channels to add. Member counts are shown against the check target's list size. |
| Talkgroups | Name, number, call type, alert, used by (derived: channels and lists referring to it). |
| Talkgroup lists | As zones, with talkgroups as members (labelled "RX group lists" where that is the CPS term). |
| Config | Radio IDs (grid: name, DMR ID) and codeplug information: source driver, files and encodings, and preserved driver-specific data (read-only). A general-settings model is in BACKLOG.md. |
| Problems | Live validation results for the working copy (the diagnostics panel); each entry jumps to its item and field. |

Each tab label shows its item count and a problem badge.

### Editing logic lives in the core

The working copy is owned by a `Session` in the wasm worker, not by the page. The page sends typed, serializable edit commands and renders rows the core formats; it never mutates the codeplug. Value parsing (frequencies, tones, DMR numbers), ID allocation, reference upkeep, sorting by typed values, and validation are therefore written once in Rust and tested without a browser (R-PLAT-01).

* `plungle-core/src/edit.rs` (with `session.rs`, `fields.rs`, `view.rs` as it grows): the `Edit` enum, serde-tagged:
  * `Add { kind, at, values }`: a new item from the given field values (a channel needs name, mode, and RX frequency; TX defaults to RX, power and timeout to *default*, FM to 12.5 kHz, DMR to TS1/CC1).
  * `Duplicate { kind, ids, with_membership }`: copies inserted after each original with new IDs and a unique name ("Name 2"), extras kept, provenance dropped; with `with_membership`, each copy joins the original's zones/scan lists/talkgroup lists right after it.
  * `Delete { kind, ids }`: removes the items and every reference to them (zone/scan list/talkgroup list members, channel talkgroup, talkgroup list, scan list, radio ID), each reported.
  * `Set { kind, ids, field, value }`: one field of one or many items; `value` is the text the user typed, parsed with the same validated types the drivers use. Atomic: a value that doesn't parse changes nothing and returns an error for the editor to show. Items the field doesn't apply to (color code on FM channels) are skipped and reported.
  * `SetMode { ids, mode }`: converts with defaults; dropped tones, talkgroups, or color codes are reported with their old values. Channel extras are cleared and reported, because driver-specific columns often depend on the mode (e.g., Anytone digital-only columns).
  * `Move { kind, ids, to }` (the selected items as a block, keeping their relative order), `Reorder { kind, order }` (apply a sorted view as the codeplug order).
  * `SetMembers { kind, id, members }` and `AddMembers { kind, id, members }` for zones, scan lists, and talkgroup lists.
  * `Batch { edits }`: several edits applied atomically as one undo step (bulk edit form); `Add` may carry `members` for a new zone or list.
  * Every command validates its ids, fields, and indexes and returns diagnostics instead of panicking. IDs are not editable in the editor (hand-edited JSON still can).
* **Undo/redo**: the session keeps a bounded history (100 steps; each command, including a bulk edit, is one step). A step stores only the changed items, or the whole list of a kind whose items were added, removed, or moved, so large codeplugs fit in a browser tab.
* **Field schema** (`fields(kind)`): key, label in CPS terms, value type (text, frequency, offset, tone, enum with options, bool, number with range, reference to a kind), the modes it applies to, and help text. The grid builds its columns and cell editors from it, so a new model field appears in the editor without TypeScript changes.
* **View rows**: display and editing strings per field, produced by the core's formatters. `view_delta` recomputes all rows and compares them with those sent last time, so derived cells (a channel's zones) are always right after any edit, undo, or redo; only changed rows and, when it changed, the new order cross to the page.
* **Sorting the view**: the core returns the IDs ordered by typed values (frequency numerically, tones by value), so the page never compares radio values itself.
* **Live validation**: after each command, the session re-runs generic + bandplan validation and, if a check target is chosen, that driver's limits (`validate::validate_target`). Diagnostics carry item and field, so the grid marks cells and rows. Measure on a 4000-channel codeplug; validate incrementally only if it is too slow.
* **Safety** (R-CONV-01/02 applied to editing): an edit changes only the fields the user targeted. Every side effect (references removed, values dropped by a mode change, extras cleared, items skipped by a bulk edit) is a diagnostic with before/after values, shown as a notice with Undo. New diagnostic prefix `E` (editing), documented in `docs/diagnostics.md`.

### Grid (web/src/grid/)

A small, hand-built grid component in vanilla TypeScript; no grid library.

* Virtualized rows (fixed row height, visible window plus overscan), sticky header and sticky name column, horizontal scroll.
* `role="grid"` with `aria-rowcount`/`aria-rowindex` and roving focus; arrow keys move between cells, Home/End, Page Up/Down.
* **Quick edit**: typing, Enter, F2, or double-click edits the focused cell with an editor chosen by field type (text, select, tone combobox accepting e.g. `100.0` or `D023N`, checkbox). Enter commits and moves down, Tab moves right, Escape cancels. A rejected value keeps the editor open with the core's message. Ctrl/Cmd+Enter commits the value to every selected row (bulk quick edit).
* **Selection**: checkbox column, click, Shift-click range, Ctrl/Cmd-click toggle, select all visible. The selection survives filtering; the toolbar shows "N selected (M hidden by filter)".
* **Quick filter**: text search over displayed cells and, for channels, mode chips (FM/AM/DMR). It filters the view only. Selecting by criteria (band, zone membership, name pattern) comes with the selection model (Phase 7).
* **Toolbar per tab**: Add, Duplicate, Delete, Edit selected (bulk form), Move (top, bottom, to position), and, on Channels, "Add to zone…"/"Add to scan list…"; on Talkgroups, "Add to talkgroup list…".
* **Bulk edit form**: every field with the common value or "(mixed)"; only fields the user changes are applied, as one undo step.
* **Sort and organize**: clicking a column header sorts the view (ascending, descending, off) without changing the codeplug; a banner offers "Make this the channel order" (`Reorder`) and "Clear sort". Drag the selected rows, or Alt+↑/↓, to move them; disabled while the view is sorted or filtered.
* **Item form**: a side panel (full screen at phone width) with all fields of one item, mode-aware, plus provenance, zones containing it, its problems, and its driver-specific data (read-only). It is the primary editing path at phone width and for screen-reader users (R-WEB-06).
* Shortcuts: Ctrl/Cmd+Z / Shift+Z undo/redo, Ctrl/Cmd+D duplicate, Delete removes the selection (no confirmation; the notice offers Undo).

### Autosave

After each change (debounced), the page stores the working copy as plungle JSON in IndexedDB, with the source name and a timestamp (supplied by the page; the core never reads the clock). On the next visit the Load tab offers to restore it or discard it; Settings can discard it too. Nothing leaves the device; the privacy notice says the working copy is kept in this browser until discarded. If storage is unavailable (private windows, quota), the page warns before it is closed with unsaved changes. "Unsaved" means changed since the last Save or Export download.

## CLI

* `plungle models` (list drivers and capabilities), `parse`, `generate`, `convert` (CPS → CPS in one step), `validate`, `merge` (Merging).
* Input: directory, zip, or single file. Output: directory or zip for multi-file packages (chosen by `.zip` extension), file or stdout for JSON.
* `--bandplan`, `--encoding <file-glob>=<encoding>`, `--format`, `--diagnostics <human|json>`, `--deny-warnings`, `-q`, `-v`. No `--filter`; instead `--select <file.json>` keeps the items a selection matches (Filtering and Selection).
* Exit codes: 0 success, 1 completed with errors, 2 usage error, 70 internal error. With `--deny-warnings`, warnings also exit 1.

## Filtering and Selection

The legacy text filter syntax (`c:3-7;mode=DMR`) is dropped. The core has a **typed selection model** instead (`plungle-core/src/select.rs`), serializable as JSON and evaluated against a codeplug (and the active bandplan) to produce item IDs in codeplug order.

```json
{ "kind": "channel",
  "match": { "all": [
    { "field": { "field": "mode", "op": "is", "value": "dmr" } },
    { "band": "Amateur 70cm" },
    { "not": { "member_of": { "kind": "zone", "id": "local" } } } ] } }
```

* Criteria: `field` (any editor field from the field schema, compared by its typed value: `is`, `is_not`, `contains`, `matches` (wildcards `*` and `?`, case-insensitive), `less`, `greater`, `between` (with `value2`), `empty`, `not_empty`), `position` (1-based range), `band` (channel RX frequency inside a bandplan band, by name), `member_of` (a channel in a zone or scan list, a talkgroup in a talkgroup list; without `id`: in any), and the combinators `all`, `any`, `not`. A selection names one item kind.
* Unknown fields, operators that don't fit the field type, and values that don't parse are diagnostics (prefix `Q`), never panics; a selection with errors selects nothing.
* **Keeping a selection** (`select::keep`): removes every item of the kind that is not selected, plus all references to the removed items, reporting each broken reference (R-CONV-06). The CLI uses it for `--select`.
* Web: "Select matching…" in the editor builds a selection with a form (criteria rows, All/Any, Not per row), previews the count, and then selects the matching rows or shows only them.
* **Find and replace in names**: an `Edit::ReplaceInNames { kind, ids, find, replace, match_case }` (plain text, not regular expressions), one undo step; names that would become empty are refused; every renamed item is reported.

## Merging

`plungle-core/src/merge.rs` combines codeplugs in order into a new codeplug:

* Items of later codeplugs are appended after those of earlier ones, kind by kind. Their IDs are re-allocated where they collide, and every reference inside the later codeplug is rewritten to match.
* A **conflict** is an item whose kind and name (case-insensitive, ignoring surrounding spaces) match an item already in the result. Identical items (same content apart from ID and provenance) are merged silently into the existing one with an info. Otherwise the resolution decides: `keep_existing` (first wins, the default and the CLI default; references in the later codeplug are pointed at the existing item), `keep_both` (the later item is added with a unique name, "Name 2"), or `replace` (the later item's content replaces the existing item in place, keeping its ID, so references to it stay valid), or, for zones, scan lists, and talkgroup lists, `combine` (one list with the existing members followed by the new ones). Each conflict is reported (prefix `M`) with the resolution taken.
* `merge::conflicts(base, incoming)` lists the conflicts so a front-end can ask the user; `merge::merge(base, incoming, &MergeOptions { default, per_item })` performs it. Codeplug-level extras are kept from the first codeplug.
* Editing: `Session::merge(incoming, options)` merges into the working copy as one undo step.
* Web: when a codeplug is open, loading files in the Load tab offers **Replace** or **Merge into the working copy**. Merging imports the files into a staging codeplug in the worker, shows the conflicts in a table (kind, name, existing vs. incoming summary, a resolution per row, and a default for all), and then merges. The Load tab lists every source merged into the working copy (name, format, counts).
* CLI: `plungle merge [--on-conflict keep-existing|keep-both|replace] <input>... [-o <output>]`: inputs are CPS exports or plungle JSON (formats auto-detected, or `--from` per run); the result is plungle JSON on stdout or the given path (R-MERGE-01).

## Phases

0. **Plan** (done 2026-12-11): requirements, plan, backlog.
1. **Spike** (done 2026-12-12 in `spike/`, see `spike/FINDINGS.md`; clock panic found and fixed, sizes acceptable, real-browser checks still manual): a throwaway minimal Rust crate compiled with `wasm-pack` and loaded by a Vite page in a Web Worker that: reads a dropped folder and a zip; decodes a Windows-1252 file with `encoding_rs`; parses one OpenGD77 CSV; writes JSON, an ODS (`write_ods_buf`), and a zip back for download. Measure module size (release + `wasm-opt`), check Chrome, Firefox, and Safari. Exit criteria: no clock panic in `zip`/`spreadsheet-ods` (or a workaround), size acceptable, folder drop works. Record findings in CONTINUITY.md.
2. **Scaffold** (done 2026-12-12): move the crate to `legacy/`; create the workspace, the three crates, `web/`; lint/format/test commands; CI (fmt, clippy, tests, wasm build, web build); `DEVELOPMENT.md`.
3. **Core foundations** (done 2026-12-12; ODS dropped; property tests not yet written): model + JSON schema, diagnostics, `FileSet` + zip, encoding, bandplan (built-in + override), validation (generic + driver limits), docs for the format and diagnostic codes. Property tests for value codecs.
4. **First vertical slice** (done 2026-12-12 except the preview deployment, which needs a push to `main`; browser behavior verified only in headless Chrome): `opengd77_rt3s` driver; CLI `models`/`parse`/`generate`/`convert`/`validate`; web UI load → review → convert with diagnostics; deployed to a preview URL.
5. **Anytone and CHIRP drivers** (done 2026-12-12; both fixtures round-trip, legacy comparison in each driver doc; CPS import not yet verified, see BACKLOG.md), each with docs, fixtures, round-trip and differential tests.
6. **Codeplug editor** (done 2026-12-12; verified in headless Chrome only, not yet Firefox, Safari, real screen readers, or touch; ~50 ms per edit and smooth scrolling at 4080 channels; wasm 588 KB gzipped) (Web UI, Codeplug Editor), in order, each step leaving the page working:
   1. Core: `Session`, `Edit` commands, field schema, view rows, view sorting, `E` diagnostics. Tests per command (including bad ids, fields, values, and indexes), undo/redo, and a property test that random command sequences never panic and leave every reference resolvable; importing a fixture and exporting it after no-op edits matches the plain export.
   2. Wasm and worker: a `Session` class (`from_import`, `from_json`, `new_empty`, `apply`, `undo`, `redo`, `fields`, `rows`, `sorted_ids`, `set_check_target`, `export`, `save_json`); the working copy stays in the worker. Node smoke test applying commands to the fixtures. Breaking change to the worker protocol (the page no longer holds the codeplug).
   3. Page restructure: top area with Load and Export tabs (Export is the former Convert step, plus Save), editor toolbar, tabs with the read-only virtualized grid replacing the review tables, Problems tab, Config tab. Autosave and restore.
   4. Editing: quick edit, selection, Add/Duplicate/Delete, bulk edit form and Ctrl/Cmd+Enter, mode changes, item form, undo/redo, side-effect notices, cell and row problem marks.
   5. Organizing: quick filter, view sort and "make this the order", move (drag, keyboard, to position), member editors for zones, scan lists, and talkgroup lists, "Add to zone/scan list/talkgroup list".
   6. Accessibility and phone-width pass, performance check on a generated 4000-channel codeplug (an edit is reflected within 100 ms on a mid-range laptop; scrolling stays smooth), user docs (`docs/editor.md`: workflows and shortcuts; README), manual browser checklist in `web/README.md`.

   Exit: a fixture can be loaded, edited with every command through keyboard alone, saved, restored after a reload, and exported; all checks pass; wasm size growth recorded in CONTINUITY.md.
7. **Selection and merge** (done 2026-12-13; web verified in headless Chrome only; wasm 624 KB gzipped) (Filtering and Selection, Merging), in order:
   1. Core: selection model, `select::keep`, `Edit::ReplaceInNames`, `merge::conflicts`/`merge::merge`, `Session::merge`; `Q` and `M` diagnostics. Tests: every criterion and operator on the fixtures, malformed selections, keep reports broken references and leaves every reference resolvable, merge of each fixture with itself (all identical) and with the others, each resolution, reference rewriting, one undo step.
   2. CLI: `merge`, `--select <file.json>` (repeatable) on `parse`, `convert`, and `generate`; parity with legacy (`parse`/`generate`/`convert`/`merge`, the filter use cases) checked for the three focus drivers and recorded in CONTINUITY.md.
   3. Wasm and worker: selection evaluation, find and replace, staging import, conflicts, merge.
   4. Web: "Select matching…", "Find and replace…", merge in the Load tab with the conflict table and the source list.
   5. Docs (`docs/selection.md` for the selection JSON, `docs/editor.md`, README CLI usage, diagnostics), browser check.

   Exit: a selection JSON written by hand selects the expected items in the CLI and the editor; two fixtures merge in the web page with per-item conflict choices and undo; all checks pass.
8. **More drivers** (done 2026-12-13: all three drivers, `qdmr` (covers many radios), `radiofoundry` (the qdmr YAML driver; a dedicated driver waits for RadioFoundry's native format) and `ailunce_hd1` (ported from legacy). Each has docs, fixtures, and tests. None is verified against its program or on a radio; see the driver docs and BACKLOG.md).
8a. **Anytone `.rdt` drivers** (done 2026-12-22, requirement R-DRV-08 added; outside the original plan): five drivers, one per model and file revision with a sample in `fixtures/` (`drivers/anytone/rdt/`, spec in `docs/radios/anytone_rdt.md`). Every sample round-trips byte for byte; the D878UV and D578UV samples match their CSV exports. No output has been opened in a CPS.
8b. **MOTOTRBO CPS 16 driver** (`mototrbo_cps16`, requirement R-DRV-09; outside the original plan; started 2026-12-23). Reads the XML inside MOTOTRBO CPS 16 `.ctb` files, decrypted beforehand by third-party tools that stay outside this repository (george-hopkins/codeplug-prepare extracts the key from the CPS, george-hopkins/codeplug decrypts and rebuilds; both MIT). XPR 7550/7550e first, then other radios CPS 16 programs. Spec and evidence: `docs/radios/mototrbo_cps16.md`. Steps:
   1. Read (done 2026-12-23): fixture `fixtures/motorola_xpr7550/basic.ctb` and its decrypted XML copied from branch `radios/motorola_xpr7550`; conventional FM and DMR channels, contacts, RX group lists, scan lists, zones (not the Channel Pool), radio ID; encrypted `.ctb` input refused with an explanation; tests `crates/plungle-core/tests/mototrbo.rs`.
   2. Fixtures for what the first one lacks, made in CPS 16 by the maintainer and decrypted (one change at a time from a known codeplug): analog "Correct PL" admit, a channel with a scan list, contact ring/alert, a channel in two zones, full-length names, a 160-channel zone, a VHF radio, a Capacity Plus channel. Also check whether the decrypt tool writes CRLF.
   3. Keep data for writing (done 2026-12-23): the document without the converted records as a codeplug extra, and per item the fields that differ from the record plungle would write (a default record of its kind and type from the fixture, with the item's values), plus the field order when it differs. The fixture round-trips byte for byte (R-DRV-04).
   4. Write (done 2026-12-23): into the kept document, or into the fixture (built in) with a `C0007` note when there is none. The converted records are rebuilt (identifiers reused or allocated, references, `Applicable` flags and derived values as in the fixture) and spliced into the original text; everything else is unchanged except references elsewhere to records that are gone (One Touch Call buttons). Frequency ranges from the codeplug's band fields (`RS_BANDMINFREQ`); power from the XPR 7000e table. Output `codeplug.ctb.xml` for `codeplug build`. Tests: round trip, edits, conversion of the RMHAM Anytone codeplug, damaged extras, unverified versions.
   5. Maintainer verification: rebuild a plungle-written file with `codeplug build`, open it in CPS 16, write it to the XPR 7550, read it back; record the result in CONTINUITY.md.
   6. Other MOTOTRBO radios (XPR 3000e, SL 7550e, XPR 5550e, ...): one fixture each, a per-model table of limits and power levels.
9. **Polish and release**: default bandplan review against FCC sources, accessibility pass, browser matrix, fuzzing the parsers, README rewrite, GitHub Pages deployment, first public release of the web page and CLI binaries. `legacy/` stays (excluded from the workspace) until the deprioritized drivers are ported or dropped.

## Risks

* **Clock access in wasm** (retired 2026-12-12): `spreadsheet-ods` → `zip` (feature `time`) calls `SystemTime::now()`, which panics on `wasm32-unknown-unknown`. Avoided by deferring ODS and keeping zip's `time` feature off; the fix if ODS returns is `time` with its `wasm-bindgen` feature.
* **Encodings unknown**: which encoding each CPS writes (and accepts) is undocumented. Mitigation: detection with user override and visible reporting; research per CPS; fixtures with non-ASCII names.
* **CPS acceptance only testable on Windows with each CPS**: generated packages can be checked against fixtures automatically, but "the CPS imports it" needs manual testing by the maintainer. Mitigation: byte-for-byte round-trip tests against real exports; a manual verification checklist per driver recorded in CONTINUITY.md.
* **Rewrite regressions**: the legacy code encodes behavior that isn't written down. Mitigation: differential tests against legacy output; intended differences listed explicitly.
* **Editor complexity**: a hand-built grid (virtualization, keyboard navigation, inline editors, drag reorder) is the largest piece of TypeScript in the project, and grids are hard to make accessible. Mitigation: build it from the field schema so it stays generic; the item form is the accessible and phone-width path; keyboard-only and screen-reader checks in the manual checklist.
* **Editor performance and memory**: re-validating and re-rendering after every edit, and undo snapshots, on a 4000-channel codeplug with large extras (the RMHAM Anytone export). Mitigation: only changed rows cross the worker boundary; undo steps store only what changed; measured natively at about 15-26 ms per edit for 4000 channels (CONTINUITY.md); deriving dirty rows from the undo step and incremental validation are the fallbacks.
* **Extras after edits**: driver-specific extras were captured for the item as it was; after edits they may no longer fit (e.g., a digital-only column on a channel switched to FM). Mitigation: mode changes clear extras with a report; drivers must tolerate extras that don't match the item.
* **Autosave privacy**: the codeplug persists in the browser's storage. Mitigation: stated in the privacy notice, restore/discard offered on load, discard in Settings, nothing stored before the user loads something.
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
* Filtering/selection and merge stay in Phase 6 (now Phase 7, see below).
* New Phase 7 (now Phase 8): qdmr, RadioFoundry, and Ailunce HD1 drivers; polish and release becomes Phase 8 (now Phase 9).
* Phases 2-4 proceed without waiting for the manual browser check of the spike.

## Decisions (2026-12-12, after Phase 5)

* New Phase 6: a graphical codeplug editor replaces the step-by-step page (top area with Load and Export tabs, tabbed editor below). Selection and merge become Phase 7, more drivers Phase 8, polish and release Phase 9.
* Editing logic lives in the core (typed edit commands on a session that owns the working copy); the page sends commands and renders rows.
* The grid is hand-built in vanilla TypeScript (no grid library), for control over accessibility, theming, and the asynchronous worker round trip.
* The Config tab covers radio IDs and codeplug information only; a general-settings model stays in BACKLOG.md.
* The working copy is autosaved in the browser (IndexedDB) and offered for restore.
* Sorting a column sorts the view; making it the codeplug order is an explicit action.
* The editor uses explicit selection; criteria-based selection waits for the Phase 7 selection model.
* Setting a channel's RX frequency keeps its offset (TX moves with it, reported with Undo); TX or Offset change the split. Actions apply only to visible rows: filtering drops hidden rows from the selection. A bulk edit is one `batch` edit (one undo step).

## Decisions (2026-12-12, before Phase 7)

* Criteria selection in the editor, find and replace in names, and merging in the web page (with per-item conflict resolution) are promoted from BACKLOG.md into Phase 7.
* Name patterns use wildcards (`*`, `?`), not regular expressions (no `regex` dependency, simpler for users); find and replace is plain text.
* Merge conflicts are by kind and name; identical items merge silently; resolutions are keep existing (default), keep both, replace, or combine (lists only).
* The CLI gets `--select <file.json>` as the replacement for the legacy `--filter`.

## Decisions (2026-12-22, Anytone `.rdt`)

* Scope widened (REQUIREMENTS §1, R-DRV-08): plungle reads and writes the Anytone CPS's own `.rdt` files, but only file revisions verified against samples. Radio memory images stay out of scope.
* Read and write, all four models (D878UV and UVII, D578UV, D868UV, D168UV): one driver per (model, revision), so the format list says exactly what is supported and another revision fails with an explanation rather than a guess.
* Unmodeled bytes are kept: opaque sections and channel records as hex extras, so a same-driver round trip is exact. Output from another format is written into the driver's sample file (`include_bytes!` of the fixture), with section A emptied and a `C0007` note that settings come from the sample.
* Section boundaries are found by trying each start in the settings block with strict checks (the block has variable-length texts); the earliest start that reads wins.
* No new diagnostic codes; the `.rdt` drivers reuse the CSV driver's rules (power, tones, TX permit, contact fallback) but not its code (its helpers are private to `write.rs`; see BACKLOG.md shared driver helpers).

## Decisions (2026-12-23, MOTOTRBO)

* The BACKLOG entry said CPS 2.0; the fixture is a CPS 16 file (`<ARCHIVE TYPE="GEMSTONE">`, codeplug version 14.00.13). CPS 2.0 writes `.ctb2`/`.xctb`, a different format; it stays in BACKLOG.md. Driver id `mototrbo_cps16`.
* plungle reads the decrypted XML only. Key extraction, decryption and encryption stay in separate repositories (today george-hopkins' tools; a reimplementation later, also outside this repository). The encrypted `.ctb` fixture is kept so those tools can be checked against it.
* XML is read with `roxmltree` (read-only DOM, positions for line numbers, DTDs refused, node limit). Writing will splice text into the original document instead of re-serializing it.
* Codeplug versions other than 14.00.13 are read with a warning (P0008), unlike `.rdt` revisions which are refused: the XML names every value. Writing refuses unverified versions.
* CPS 16 build 828 is the CPS version (maintainer, 2026-12-23; the first request said 328).
* Output from another format is written into the fixture as a template (maintainer, 2026-12-23), like the `.rdt` drivers, with a `C0007` note that the radio settings, band and serial number come from the sample.
* Kept data: the document (about half the size of the file) as a codeplug extra, and per item only what differs, each field as the CPS wrote it (`ListID="*"`), so the extras stay readable in the JSON. Element order is kept only where it differs (2 of 17 channels in the fixture).
* Values: High/Low power are read as the XPR 7000e wattages for the band; "Color Code Free" (`MTCHCLRCD`) is `DifferentColorCode`; an unknown admit value reads as channel free; squelch `TIGHT` stays in the kept fields; the Channel Pool is not a zone. References use the `TYPE`/`ID` elements (or `TypeID` and the text where those are missing), never the stale `Alias` attribute. No new diagnostic codes.

## Open Questions

* None at the moment.
