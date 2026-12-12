# REQUIREMENTS.md - plungle

plungle shall be a cross-platform command-line tool that converts radio codeplugs between radio-specific CPS export/import packages and a standardized, shared, device-agnostic codeplug format, so that a codeplug maintained for one radio can be translated to another. It shall also validate codeplugs and support filtering and merging them.

This repository shall contain the source code, test fixtures (`fixtures/`), and documentation (`README.md`, `docs/`). Requirements use "shall" for mandatory behavior and "should" for desirable behavior. Values marked *(default)* shall be user-adjustable. Features under [Future](#11-future) are out of scope until promoted.

## 1. Scope

* plungle shall work only with the files a vendor CPS (or CHIRP, OpenGD77 CPS, etc.) exports and imports. Reading or writing binary codeplugs and programming radios directly are out of scope (see qdmr for that).
* plungle shall be usable entirely offline, without any radio or CPS installed.

## 2. Definitions

* **Codeplug**: the configuration of a radio: channels, zones, scan lists, DMR talkgroups (contacts), talkgroup lists (RX group lists), and radio settings such as DMR radio IDs.
* **CPS**: customer programming software, the vendor tool that reads/writes a radio and exports/imports its codeplug as files (usually a directory of CSV files).
* **Export package**: the file(s) a CPS exports or imports for one codeplug.
* **Intermediary format**: plungle's standardized, device-agnostic codeplug representation (`structures::Codeplug`) and its serializations (JSON, ODS, text).
* **Driver** (model): the code that reads and/or writes one CPS's export package, identified by a model name such as `anytone_x78`.
* **Radio properties**: a driver's limits and capabilities (supported modes, maximum counts, maximum name lengths).
* **Complaint**: a validation finding with a severity (error, warning, info) and the offending item.
* **Bandplan**: a list of named frequency bands (with nominal repeater offsets and whether they are amateur bands) used for validation.

## 3. Platform and Technology

* R-PLAT-01: plungle shall run on macOS, Linux, and Windows from one codebase. macOS is the primary development platform.
* R-PLAT-02: plungle shall be a single Rust binary with a `clap` command-line interface and shall be buildable with `cargo build --release` and installable with `cargo install --path .`.
* R-PLAT-03: `plungle --version` shall report the crate version and, when built from a git checkout, the commit SHA and branch.

## 4. Command-Line Interface

* R-CLI-01: `plungle parse <model> <input> [output]` shall read a CPS export package with the given driver and write the intermediary format to `output` (stdout if omitted).
* R-CLI-02: `plungle generate <model> <input> <output>` shall read an intermediary file and write a CPS import package for the given driver to `output` (a directory or file, as the CPS expects), creating it if needed.
* R-CLI-03: `plungle merge <inputs...>` shall combine several intermediary codeplugs into one (R-MERGE-01).
* R-CLI-04: Global options shall include `--format` (intermediary format), `--filter` (R-FILT-01), `--quiet`, `--verbose` (repeatable), and `--color` (auto/always/never).
* R-CLI-05: All diagnostics shall go to stderr; stdout shall carry only codeplug data, so output can be piped.
* R-CLI-06: An unknown model shall be reported with the list of models that support the requested operation. Errors shall exit with a non-zero status.

## 5. Intermediary Format

* R-FMT-01: The intermediary codeplug shall represent: channels (index, name, mode AM/FM/DMR, RX/TX frequency, RX only, TX timeout, power, TX permit, scan membership or scan list, FM bandwidth/squelch/RX and TX tones (CTCSS or DCS), DMR timeslot/color code/talkgroup or talkgroup list/radio ID), zones, scan lists, DMR talkgroups (ID, name, call type, alert), DMR talkgroup lists, DMR radio IDs, and the source driver.
* R-FMT-02: Values that a radio leaves at its own default (power, squelch, timeout) shall be representable as "default", distinct from explicit values.
* R-FMT-03: Frequencies shall be stored as exact fixed-point values; conversion shall never introduce floating-point round-off.
* R-FMT-04: Items shall reference each other by name (zones and scan lists list channel names; channels name their talkgroup or talkgroup list).
* R-FMT-05: JSON shall be the primary serialization and shall round-trip losslessly. ODS (spreadsheet) shall be supported for reading and writing so codeplugs can be edited by hand. A human-readable text rendering shall be available for output.
* R-FMT-06: The serialization format shall be chosen by `--format`, or else by the file extension (`.json`, `.ods`, `.txt`), else a documented default.

## 6. Drivers

* R-DRV-01: Each driver shall declare its radio properties and implement parsing, generation, or both. A driver that cannot parse (or generate) shall say so clearly.
* R-DRV-02: Generated packages shall be accepted by the target CPS without manual editing of the files: exact file names, column names and order, quoting, line endings, and value spellings as the CPS exports them.
* R-DRV-03: Fields of the target format that the intermediary format does not model shall be written with the CPS's default values.
* R-DRV-04: Parsing then generating with the same driver should reproduce the original export for the fields plungle models.
* R-DRV-05: Supported drivers: `ailunce_hd1` (Ailunce HD1), `alinco_djmd5t` (Alinco DJ-MD5T/TGP), `anytone_x78` (Anytone AT-D878UV and similar), `chirp_generic` (CHIRP CSV, FM radios), `opengd77_rt3s` (OpenGD77 CPS, Retevis RT3S), `tyt_mduv390` (TYT MD-UV390, generate only).
* R-DRV-06: Each driver shall document in `docs/radios/<model>.md` the CPS version it targets, how to export/import with that CPS, its limitations, and the radio's properties with their source.

## 7. Conversion Fidelity and Safety

* R-CONV-01: Conversion shall never silently alter a channel's RX/TX frequencies, tones, or TX permission.
* R-CONV-02: When the target cannot represent a value (mode, tone, power level, name length, count, list size), plungle shall map it to the closest safe equivalent (e.g., lower power, RX only, truncated name) and report what changed, or exclude the item with an error, rather than emit an invalid package.
* R-CONV-03: Power levels shall be mapped through watts where known, choosing the nearest target level not above the source level.
* R-CONV-04: References broken by conversion or filtering (a zone listing a removed channel, a channel naming a missing talkgroup) shall be reported.

## 8. Validation

* R-VAL-01: Every parsed, read, or merged codeplug shall be validated, and complaints shall be printed with severity, item index, and name.
* R-VAL-02: Generic validation shall check for an empty codeplug, empty names, frequencies outside known bands (TX more strictly than RX; RX-only channels exempt from TX checks), crossband channels, repeater offsets that do not match the band's nominal offsets, and transmitting outside amateur bands (including MURS and FRS/GMRS).
* R-VAL-03: Model-specific validation shall check the target's radio properties (supported modes, maximum channels and zones, maximum name lengths).
* R-VAL-04: A default bandplan shall be embedded in or shipped with the tool, and the user shall be able to override it with a `bandplan.json` file.

## 9. Filtering and Merging

* R-FILT-01: `--filter` shall select a subset of channels, zones, talkgroups, and talkgroup lists by index ranges and criteria (e.g., `c:3-7;mode=DMR`), applied before validation and output. The syntax shall be documented.
* R-MERGE-01: Merging shall combine codeplugs in argument order, appending items with renumbered indexes; an item whose name already exists shall be skipped (first wins) and reported. The result shall be written to stdout or a given output path.

## 10. Testing and Documentation

* R-TEST-01: Each driver shall have at least one fixture: a real CPS export (with the native CPS file it came from) and the CPS version recorded.
* R-TEST-02: Automated tests shall cover parsing every fixture, same-driver round trips (R-DRV-04), and cross-driver round trips (A → B → A) for drivers with overlapping features, and shall be runnable from any working directory.
* R-DOC-01: `README.md` shall cover installation, usage with a worked example, and the supported-driver table with status; `docs/` shall hold the intermediary format, filter syntax, and per-driver documentation.

## 11. Future

Promote to a numbered section before implementing.

* qdmr driver (YAML codeplugs; covers numerous Radioddity, TYT, Retevis, Anytone, and Baofeng radios).
* CPEditor driver (Kydera CDR-300UV, Retevis RT73, Radioddity DB25-D/DB40-D/GD-8).
* Motorola XPR7550/XPR7550e, then XPR6550; Yaesu FT-3D; Alinco DJ-500/DR-MD500.
* Improved scan list support.
* Batch editing operations.
* TUI for editing codeplugs.
* Precompiled release binaries.
