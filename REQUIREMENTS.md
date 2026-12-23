# REQUIREMENTS.md - plungle

plungle shall convert radio codeplugs between radio-specific CPS export/import packages and a standardized, shared, device-agnostic codeplug format, so that a codeplug maintained for one radio can be translated to another. Its primary form shall be **plungle-web**, a statically hosted web page that does all processing in the browser; a command-line tool shall provide the same conversions. Both shall validate codeplugs and explain every problem and every change they make in terms the user can act on. The web page shall also be a graphical codeplug editor.

This repository shall contain the source code, test fixtures (`fixtures/`), and documentation (`README.md`, `docs/`). Requirements use "shall" for mandatory behavior and "should" for desirable behavior. Values marked *(default)* shall be user-adjustable. The design is in [PLAN.md](PLAN.md); work outside these requirements is tracked in [BACKLOG.md](BACKLOG.md) and shall not be implemented until promoted here.

## 1. Scope

* plungle shall work only with the files a CPS (or CHIRP, OpenGD77 CPS, etc.) exports and imports, and with a CPS's own codeplug save files where their layout has been verified against real files (Anytone CPS `.rdt`, R-DRV-08; the XML inside MOTOTRBO CPS 16 `.ctb` files, R-DRV-09). Reading or writing radio memory images and programming radios directly are out of scope.
* All processing shall happen on the user's device. The web page shall not send codeplug data anywhere and shall work offline once loaded.

## 2. Definitions

* **Codeplug**: the configuration of a radio: channels, zones, scan lists, DMR talkgroups (contacts), talkgroup lists (RX group lists), radio IDs, and settings.
* **CPS**: customer programming software, the tool that reads/writes a radio and exports/imports its codeplug as files (usually several CSV files).
* **Package**: the set of files a CPS exports or imports for one codeplug, held in memory as named byte buffers.
* **Shared format**: plungle's device-agnostic codeplug model and its JSON serialization.
* **Driver**: the code that reads and/or writes one CPS's package, identified by an ID such as `anytone_x78`.
* **Driver limits**: a driver's capabilities and limits (supported modes, maximum counts, name lengths, list sizes).
* **Diagnostic**: a structured report of a problem or change: code, severity, message, location, help, and (for conversions) the before/after value.
* **Severity**: *error* (an item or the operation could not be completed), *warning* (completed, but the result differs from the input or is probably wrong), *info* (no action needed).
* **Bandplan**: a list of named frequency bands with nominal repeater offsets and whether they are amateur bands, used for validation.
* **Core**: the Rust library that implements all conversion, validation, and format logic, shared by the web page and the CLI.

## 3. Platform and Architecture

* R-PLAT-01: All conversion, validation, editing, and format logic shall be implemented once, in Rust, in a core library with no file system access, no printing, and no global state. Front-ends shall contain no conversion logic.
* R-PLAT-02: The project shall be a Cargo workspace with separate crates for the core, the CLI, and the WebAssembly bindings, plus a TypeScript web front-end.
* R-PLAT-03: The core shall compile for `wasm32-unknown-unknown` and for native macOS, Linux, and Windows. Core dependencies shall be wasm-compatible (pure Rust, no clock or OS access at run time unless supplied by the caller).
* R-PLAT-04: The web page shall be a static site (HTML, JS, CSS, wasm) with no server-side code, hosted on GitHub Pages (served from the repository's project sub-path) and deployed by GitHub Actions. It shall support current versions of Chrome, Firefox, Safari, and Edge.
* R-PLAT-05: The CLI shall be a single native binary named `plungle`.
* R-PLAT-06: Versions shown by both front-ends shall include the release version and, for development builds, the git commit.

## 4. Robustness and Error Handling

* R-ROB-01: No input (any bytes, any file names, any JSON) shall cause a panic, hang, or unbounded memory use in the core. The core shall be checked by lints that forbid `unwrap`, `expect`, `panic`, and unchecked indexing outside tests, and its parsers should be fuzzed.
* R-ROB-02: Problems shall be returned as diagnostics, never printed or silently ignored. Every operation shall return its result (possibly partial) together with all diagnostics.
* R-ROB-03: Failure shall be as local as possible: an invalid field value is replaced by a default with a warning; an invalid record is skipped with an error; only a missing, unreadable, or unrecognized package aborts the operation, with an error that says what was expected and what was found.
* R-ROB-04: If an internal error (a bug) occurs anyway, the front-end shall show that it is a plungle bug, not a user error, and offer a copyable bug report (version, driver, operation, error text) that excludes codeplug contents unless the user chooses to include them.
* R-ROB-05: Developer logging shall be separate from user diagnostics: CLI verbosity flags and the browser console (development builds only).

## 5. Diagnostics and User Notification

* R-DIAG-01: Each diagnostic shall have a stable code, a severity, a plain-language message, a location, and where possible a help text stating what the user can do. Codes shall be documented in `docs/diagnostics.md`.
* R-DIAG-02: Locations shall identify the source file, line, and column name for CPS input, and the item kind, name, and field for the model, so the user can find the problem in their CPS or codeplug.
* R-DIAG-03: Every value that conversion changes or drops (unsupported mode, remapped tone or power, truncated or renamed name, list or count overflow, dropped reference, unrepresentable character) shall produce a diagnostic with the before and after values. A conversion report shall summarize these by kind with counts.
* R-DIAG-04: The web page shall present diagnostics grouped by severity and by item, filterable, with counts, and shall link each to its documentation. Errors shall be shown before any download, and downloading a result with errors shall require confirmation.
* R-DIAG-05: Diagnostics and the conversion report shall be downloadable (text and CSV) from the web page, and printable as human-readable text or JSON from the CLI.
* R-DIAG-06: Messages shall use radio terminology the user knows from their CPS (channel, zone, talkgroup, RX group list), name the driver's own column names when pointing at input, and avoid internal type names.

## 6. Packages and Files

* R-PKG-01: The core shall operate on in-memory packages (relative path → bytes). Drivers shall not access the file system. File name lookup shall be case-insensitive and independent of path separators.
* R-PKG-02: Input packages shall be accepted as individual files, a folder, or a zip archive (web: file picker, folder picker, and drag and drop; CLI: file, directory, or `.zip`).
* R-PKG-03: When an output consists of more than one file, the web page shall always download it as a single zip archive, which shall include a README with the target CPS's import instructions. A single-file output shall download directly. The CLI shall write a directory or a zip (by `.zip` extension).
* R-PKG-04: Zip handling shall guard against path traversal, absolute paths, and excessive decompressed size.

## 7. Text Encoding

* R-ENC-01: Every input text file's encoding shall be determined explicitly: BOM (UTF-8, UTF-16 LE/BE), else valid UTF-8, else the driver's declared legacy encoding, with a user override per package (web) or per file pattern (CLI).
* R-ENC-02: The detected or chosen encoding of each file shall be shown to the user, and every replacement character produced while decoding shall be reported with its location.
* R-ENC-03: Each driver shall declare, per output file, the encoding, BOM, line terminator, quoting, and header that its CPS expects, matching a real export from that CPS.
* R-ENC-04: Characters that the target encoding cannot represent shall be transliterated where an obvious equivalent exists or replaced, and reported per item (R-DIAG-03).
* R-ENC-05: plungle's JSON shall be UTF-8 without BOM.

## 8. Codeplug Model and Shared Format

* R-MODEL-01: The model shall represent: channels (name, mode, RX/TX frequency, RX only, TX timeout, power, TX permit, scan settings, FM bandwidth/squelch/RX and TX tones (CTCSS or DCS with polarity), DMR timeslot/color code/talkgroup or talkgroup list/radio ID), zones, scan lists, DMR talkgroups (ID, name, call type, alert), DMR talkgroup lists, DMR radio IDs, and general settings.
* R-MODEL-02: Values shall use validated types: frequencies as exact integers (no floating-point round-off), CTCSS in 0.1 Hz, DCS as code and polarity, power as "default" or an explicit level, DMR IDs within 24 bits, color code 0-15, timeslot 1-2. Mode-specific data shall be impossible to mix (an FM channel cannot carry DMR fields).
* R-MODEL-03: Values a radio leaves at its own default (power, squelch, timeout) shall be representable as "default", distinct from explicit values.
* R-MODEL-04: Items shall reference each other by stable IDs, so references survive renaming, duplicate names, and name truncation. IDs shall be generated from names on import (readable, unique within their kind) and may be edited by hand. Item order shall be the order in which they are listed.
* R-MODEL-05: Items should carry provenance (source driver, file, row) and driver-specific fields the model does not cover, so a same-driver round trip preserves them; other drivers ignore them.
* R-FMT-01: JSON shall be the serialization of the shared format (spreadsheet/ODS support is deferred, BACKLOG.md): versioned schema, lossless round trip, readable for hand editing, documented in `docs/`. Older schema versions shall be migrated with an info diagnostic; newer ones rejected with an error.

## 9. Drivers

* R-DRV-01: Each driver shall declare its ID, display name, supported radios, targeted CPS version, capabilities (parse, generate), limits, expected files, and export/import instructions, all shown in both front-ends.
* R-DRV-02: Generated packages shall be accepted by the target CPS without manual editing: exact file names, column names and order, quoting, line endings, encoding, and value spellings, as verified against real exports in `fixtures/`.
* R-DRV-03: Fields of the target format that the model does not cover shall be written with the CPS's default values.
* R-DRV-04: Parsing then generating with the same driver shall reproduce the original export byte-for-byte for the fixtures (modeled fields plus preserved driver-specific fields). Fixtures added before 2026-12-12 had their line endings normalized by git, so they are compared ignoring CR (CONTINUITY.md).
* R-DRV-05: The core should detect the driver of an uploaded package and suggest it; the user shall be able to choose a different one.
* R-DRV-06: The initial drivers shall be rewritten from scratch in the core, using the legacy implementation and fixtures as reference: `opengd77_rt3s` (OpenGD77 CPS, Retevis RT3S), `anytone_x78` (Anytone AT-D878UV and similar), and `chirp_generic` (CHIRP CSV). They shall be followed by a qdmr native YAML driver (covering the radios qdmr supports and RadioFoundry's editor format), RadioFoundry support, and `ailunce_hd1` (Ailunce HD1) ported from legacy. The legacy `alinco_djmd5t` and `tyt_mduv390` drivers are deferred (BACKLOG.md). Drivers for Anytone CPS `.rdt` files follow (R-DRV-08).
* R-DRV-07: Each driver shall be documented in `docs/radios/<id>.md`: CPS version, export and import steps, file and column reference, encoding, limitations, and limits with their source.
* R-DRV-08: plungle shall read and write the codeplug files (`.rdt`) that the Anytone CPSs for the AT-D878UV, AT-D878UVII, AT-D578UV, AT-D868UV(E), and AT-D168UV save and open. Only file revisions whose layout has been verified against real files in `fixtures/` shall be accepted; any other revision shall be rejected with an error naming the revision and model found and those supported. Everything in the file that plungle does not model shall be preserved byte for byte from the source file (or, when the source was another format, taken from a template saved by that CPS), so a same-driver round trip reproduces the file exactly (R-DRV-04).
* R-DRV-09: plungle shall read and write the XML codeplug document that MOTOTRBO CPS 16 stores encrypted in its `.ctb` files, for the Motorola XPR 7550/7550e first and other MOTOTRBO radios that CPS 16 programs after. Decrypting and encrypting `.ctb` files (and extracting the key from the CPS) shall stay in separate tools outside this repository; plungle shall not include, download, or run them, and shall explain the step when given an encrypted file. Only codeplug versions verified against real files shall be written; others shall be read with a warning. Writing shall keep everything plungle does not model from the radio's own codeplug, so a same-driver round trip reproduces the document (R-DRV-04); without one, plungle shall write into its built-in sample codeplug and report it.

## 10. Conversion Fidelity and Safety

* R-CONV-01: Conversion shall never silently alter a channel's RX/TX frequencies, tones, or TX permission.
* R-CONV-02: When the target cannot represent a value, plungle shall choose the safest equivalent (e.g., lower power, RX only, no TX) or omit the item, and report it (R-DIAG-03). It shall never emit a package the target CPS would reject because of a value plungle could have checked.
* R-CONV-03: Power levels shall be mapped through their nominal output power where known, choosing the nearest target level that does not exceed the source level.
* R-CONV-04: Names shall be fitted to the target's length limit and made unique where the target requires it, and each change reported.
* R-CONV-05: When the target's count limits (channels, zones, list sizes) are exceeded, excess items shall be omitted in order with an error naming them.
* R-CONV-06: References broken by conversion or filtering shall be reported.

## 11. Validation and Bandplan

* R-VAL-01: Every imported or merged codeplug shall be validated, and validation against a chosen target driver's limits shall run before generation.
* R-VAL-02: Generic validation shall check for an empty codeplug, empty or duplicate names, frequencies outside known bands (TX more strictly than RX; RX-only channels exempt from TX checks), crossband channels, repeater offsets that do not match the band's nominal offsets, and transmitting outside amateur bands (including MURS and FRS/GMRS).
* R-VAL-03: Driver-specific validation shall check the target's limits (supported modes, frequency ranges, counts, name lengths, list sizes).
* R-BAND-01: A default US bandplan shall be compiled into the core; loading it cannot fail at run time. Its band edges and frequencies shall be validated against FCC 47 CFR §97.301 (amateur) and Part 95 (MURS, FRS/GMRS), with the source recorded per band.
* R-BAND-02: The user shall be able to override the bandplan with a file (web: upload in settings, kept for the session and optionally remembered in the browser; CLI: `--bandplan`). An invalid bandplan shall be rejected with diagnostics, keeping the previous one active.
* R-BAND-03: The active bandplan's name and source shall be shown with validation results, and the default bandplan shall be downloadable as a starting point for editing.
* R-BAND-04: The bandplan file shall have a versioned, documented schema.

## 12. Web UI

* R-WEB-01: The page shall have a top area with a *Load* tab and an *Export* tab, and the codeplug editor (section 13) below it. The Load tab shall load a CPS package or a plungle JSON file, or start an empty codeplug; show the selected driver's export instructions, the loaded files with their encodings, and the import diagnostics. Loading shall replace the working copy, after confirmation if it has unsaved changes. When a codeplug is open, the Load tab shall offer to replace it or merge the new codeplug into it (R-MERGE-03).
* R-WEB-02: The Export tab shall save the working copy as plungle JSON and export it to every driver that can generate, showing the target's import instructions and the conversion report before download.
* R-WEB-04: Processing shall run in a Web Worker; the page shall stay responsive and show progress for large codeplugs.
* R-WEB-05: The page shall state clearly that files never leave the device and that the user must verify the result and their license privileges.
* R-WEB-06: The page shall be usable with keyboard and screen readers, at phone width, and in light and dark themes.
* R-WEB-07: The working copy shall be saved automatically in the browser's own storage after each change (never sent anywhere), offered for restore on the next visit, and discardable at any time. If browser storage is unavailable, the page shall warn before it is closed with unsaved changes.

## 13. Codeplug Editor

* R-EDIT-01: The editor shall have tabs for channels, zones, scan lists, talkgroups, talkgroup lists (RX group lists), config (radio IDs and codeplug information: source, files, encodings, preserved driver-specific data read-only), and problems. Each tab shall show its item count and number of problems.
* R-EDIT-02: Edits shall be typed commands applied by the core to the working copy; the front-end shall not modify the codeplug itself. Entered values shall be parsed by the core into the model's validated types; a value that does not parse shall be rejected with a message and change nothing.
* R-EDIT-03: Quick edit: any field of any item shall be editable in place in a table, with the keyboard alone (move between cells, start, commit, cancel). Fields that do not apply to an item (e.g., color code on an FM channel) shall not be editable. Each item shall also have a form with all its fields, usable at phone width.
* R-EDIT-04: The user shall be able to add, duplicate, and delete items. Duplicates shall be inserted after their originals with new IDs and unique names, optionally joining the same zones and lists. Deleting shall remove every reference to the deleted items and report each.
* R-EDIT-05: Bulk edit: the user shall be able to select items (single, range, all) and set a field on all of them in one step. Items the field does not apply to shall be skipped and reported.
* R-EDIT-06: Sort and organize: the user shall be able to sort the table by any column without changing the codeplug, make a sorted view the codeplug order, move selected items (drag, keyboard, to a position), filter the table by text and mode, edit the members of zones, scan lists, and talkgroup lists (add, remove, reorder), and add selected channels or talkgroups to a zone or list.
* R-EDIT-07: Every edit shall be undoable and redoable; a bulk operation shall be one step; at least 50 steps shall be kept.
* R-EDIT-08: The working copy shall be validated after every edit (R-VAL-01, R-VAL-02), and, when the user chooses a target driver, against its limits (R-VAL-03). Problems shall be marked on the affected items and fields and listed in the problems tab, each leading to its item.
* R-EDIT-09: An edit shall change only the fields the user targeted. Every side effect (references removed, values dropped by a mode change, driver-specific data cleared, items skipped) shall be reported as a diagnostic with before and after values, with the option to undo.
* R-EDIT-10: The editor shall stay responsive with 4000 channels: an edit should be reflected within 100 ms on a mid-range laptop, and scrolling shall stay smooth.

## 14. Command-Line Interface

* R-CLI-01: Subcommands: `models` (list drivers and capabilities), `parse` (CPS package → shared format), `generate` (shared format → CPS package), `convert` (CPS package → CPS package), `validate`, and `merge`.
* R-CLI-02: Global options shall include `--bandplan`, `--encoding`, `--format`, `--diagnostics human|json`, `--deny-warnings`, `--quiet`, `--verbose` (repeatable), and `--color`.
* R-CLI-03: Diagnostics and logs shall go to stderr; stdout shall carry only codeplug data or machine-readable diagnostics.
* R-CLI-04: Exit codes: 0 success, 1 completed with errors (or warnings with `--deny-warnings`), 2 usage error, 70 internal error.

## 15. Filtering and Merging

* R-FILT-01: The core shall provide a typed, serializable (JSON) selection model that selects channels, zones, scan lists, talkgroups, talkgroup lists, or radio IDs by ID: criteria on any editor field (compared by typed value; name patterns with `*` and `?` wildcards), position range, band, and membership in zones, scan lists, or talkgroup lists, combined with all/any/not. There is no text filter syntax. Invalid selections shall be reported as diagnostics. Removing the items a selection does not match shall report the references it breaks (R-CONV-06). The selection format shall be documented in `docs/`.
* R-FILT-02: The editor shall offer "select matching": the user builds a selection with a form, sees how many items match, and selects them or shows only them.
* R-FILT-03: The editor shall offer find and replace in the names of the selected (or all visible) items, as one undo step, refusing names that would become empty and reporting every renamed item.
* R-FILT-04: The CLI shall accept selections as JSON files (`--select`, repeatable) on `parse`, `generate`, and `convert`, keeping only the matching items.
* R-MERGE-01: Merging shall combine codeplugs in order, re-allocating IDs and rewriting references so that every reference stays valid. An item whose kind and name match an existing item is a conflict: identical items shall be merged with an info; otherwise the existing item is kept (first wins, the default), both are kept (the later one renamed), the later one replaces the existing one, or (for zones and lists) their members are combined, and each conflict shall be reported with the resolution taken.
* R-MERGE-02: The CLI `merge` command shall take any number of CPS exports or plungle JSON files, a default conflict resolution, and write plungle JSON to stdout or a given path.
* R-MERGE-03: The web page shall let the user load further codeplugs into the open working copy: it shall list the conflicts with a resolution per item and a default for all, merge as one undo step, and list every source merged into the working copy.

## 16. Testing and Documentation

* R-TEST-01: Each driver shall have at least one fixture: a real CPS export, the native CPS file it came from, and the CPS version recorded. Fixtures shall not be edited.
* R-TEST-02: Automated tests shall cover: parsing every fixture (model and diagnostics snapshots), same-driver round trips (R-DRV-04), cross-driver round trips, value codecs (property tests), encodings, malformed input (no panics), edit commands (including random command sequences: no panics, every reference still resolves), selections, merging, and the wasm bindings. Tests shall not depend on the working directory.
* R-TEST-03: Until the legacy implementation is removed, driver output shall be compared against it, with intended differences listed in the tests.
* R-TEST-04: CI shall run formatting, lints (warnings as errors), tests, the wasm build, and the web build on every push.
* R-DOC-01: `README.md` shall cover what plungle does, the web page link, CLI installation and usage, and the driver table with status. `docs/` shall cover the shared format, the bandplan format, the selection format, the codeplug editor (workflows and keyboard shortcuts), diagnostic codes, and each driver. `DEVELOPMENT.md` shall cover layout, prerequisites, and commands.
