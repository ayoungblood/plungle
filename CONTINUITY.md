# CONTINUITY.md - plungle

This document captures important research, decisions, domain knowledge, and implementation details accumulated during the development of plungle. Agents should update this file when they discover or apply non-obvious information that would benefit future sessions. If information is found to be inaccurate or out of date it should be removed or amended appropriately.

Entries seeded 2026-12-11 from driver header comments, `docs/`, and fixtures; unless marked verified, they have not been re-checked against a CPS.

---

## Sources

* CPS versions the drivers were written against (exports change between versions; record the version for any new finding):
  * `ailunce_hd1`: HD1(GPS) CPS v3.03.
  * `alinco_djmd5t`: DJ-MD5T CPS v1.13e, radio DJ-MD5TGP fw v1.13e (CPS/firmware/manuals: https://www.remtronix.com/digital-radio/discontinued/dj-md5tgp/).
  * `anytone_x78`: Anytone D878UV CPS 3.04, tested on a D878UV Plus modded for APRS.
  * `chirp_generic`: CHIRP next-20241108 (tone columns: https://chirpmyradio.com/projects/chirp/wiki/MemoryEditorColumns, https://chirpmyradio.com/projects/chirp/wiki/DevelopersToneModes).
  * `opengd77_rt3s`: OpenGD77 CPS R2024.09.13.02, Retevis RT3S on OpenGD77 20240908.
  * `tyt_mduv390`: TYT MD-UV380 CPS V2.41 (current as of 2025-02-25).
* Related tools: qdmr by DM3MAT (https://dm3mat.darc.de/qdmr/, YAML codeplugs; format notes for 0.11.2 in `src/radios/qdmr_generic.rs`), CPEditor by MM7DBT (https://www.cpeditor.co.uk/). Both are planned drivers.
* `fixtures/anytone_d878uv/rmham_anytone_2024-11-27/` is a large real-world Anytone export, used as a same-radio round-trip stress test.
* RadioFoundry (https://radiofoundry.org/, MIT, https://github.com/radiofoundry/radiofoundry; checked 2026-12-12): open multi-mode (DMR/P25/NXDN/FM) firmware for TYT/Retevis MD-series, Baofeng DM-series, Radioddity DB25-D PRO and more. The radio stores a binary open-firmware layout (56-byte BCD channel records); its Codeplug Editor reads and writes qdmr YAML (spec mirror: https://radiofoundry.org/docs/spec/qdmr-yaml.html); a native codeplug format is a draft, not implemented (https://radiofoundry.org/docs/spec/codeplug-native.html). Supported-radio list: https://radiofoundry.org/radios/index.html.
* MotoTRBO: branch `radios/motorola_xpr7550` (last commit 2025-06-24) has fixture `fixtures/motorola_xpr7550/basic.ctb` (CPS 2.0 codeplug) with its decoded XML (`basic.ctb.xml`, ~10k lines) and scripts to explode/filter/sort the XML; `src/radios/motorola_xpr7550.rs` parses channels/talkgroups partially, write is a stub.
* Unmerged driver work lives on `radios/*` branches (alinco_dj-500, alinco_drmd500, anytone_d878uv, cpeditor_radioddity, motorola_xpr7550, qdmr_generic, radioddity_db25d, yaesu_ft3d).

## CPS formats

* Anytone and Alinco (same OEM lineage, nearly identical formats): "Export All" writes one CSV per table plus a `.LST` index. All fields quoted (`QuoteStyle::Always`), CRLF. Power `[Low, Mid, High, Turbo]` in CSV; Anytone ≈ 1/2.5/5/7 W; Alinco CPS UI shows `[Small, Low, Mid, High]` (manual: 0.2/1/2.5/5 W), but `alinco_djmd5t` currently parses Turbo/High/Mid/Low as 7/5/2.5/1 W like Anytone; unverified with a power meter. Analog channels still carry a DMR contact (the first digital contact). "Busy Lock/TX Permit" is one column holding the union of the analog Busy Lock (`Off, Repeater, Busy`) and digital TX Permit (`Always, ChannelFree, Different Color Code, Same Color Code`) options; defaults `Off` analog / `Always` digital.
* Alinco: contact ID lists are `|`-separated and double-quoted inside an already-quoted field; the `csv` crate writes triple quotes, so the driver post-processes the file to collapse them.
* OpenGD77: frequencies zero-padded to 5 decimals; analog-only columns are blank for digital channels and vice versa. Power `Master, P1..P9, -W+` = default, 50 mW, 250 mW, 500 mW, 750 mW, 1, 2, 3, 4, 5 W, user-set (`-W+` may be ~6 W or < 50 mW). TOT 15-495 s, 0 = infinite. A channel uses either `Contact` or `TG List`, the other is `None`. TG lists hold up to 32 contacts.
* CHIRP: a single CSV. TX frequency is encoded by `Duplex` (`+`/`-` offset, `split` = Offset is the TX frequency, `off` = RX only). Tones use Tone mode (`Tone`, `TSQL`, `DTCS`, `Cross`) plus `CrossMode`; only those four modes are supported.
* **Fixture line endings are not original**: `.gitattributes` had `* text=auto` and commit a60b5fd ("Fix line endings", 2025-03-19) normalized every fixture CSV to LF in git, so the repository can't tell whether a CPS wrote CRLF. The legacy drivers write CRLF everywhere (presumably matching the CPSs). Since 2026-12-12 `fixtures/** -text` keeps new fixtures byte-exact; existing ones stay LF. Compare generated output to these fixtures ignoring CR, and re-export fresh fixtures to settle each CPS's real line endings.
* OpenGD77 (full spec: `docs/radios/opengd77_rt3s.md`, researched 2026-12-12 from the fixture, legacy code, and secondhand web sources; nothing CPS-verified):
  * Export = six files, all written even when empty: `Channels.csv` (28 cols), `Contacts.csv` (4), `TG_Lists.csv` (33), `Zones.csv` (81), `APRS.csv` (14, header only in fixture), `DTMF.csv` (2, header only). No BOM, ASCII, unquoted, no trailing delimiters. Import replaces the open codeplug and needs the exact file names in one folder. Older CPS versions had a 24-column `Channels.csv` and may use the Windows list separator (`;`) in some locales: find columns by header name, sniff the delimiter.
  * Frequencies are written with a literal leading TAB and 5 decimals (`\t146.52000`): trim on read, emit on write.
  * Header spellings are irregular: `Rx Frequency` vs `RX Tone`, `Colour Code`, `Bandwidth (kHz)`, `TS1_TA_Tx` vs `TS2_TA_Tx ID`, `Use location`.
  * Analog rows blank the DMR columns; digital rows blank bandwidth/tones/squelch; unset references are `None`, not blank. Squelch `Disabled` = use the radio's global setting (not "open"); range of `N%` unclear (fixture has 80%, a firmware doc implies max 65%).
  * Power `Master` (default), `P1`-`P9` = 50/250/500/750 mW, 1/2/3/4/5 W, `-W+` = user-set (unknown watts). TOT seconds, 0 = none.
  * References are by name across files, so names must be unique after truncation. Name lengths: channel 15? (legacy used 16; fixture max 14), zone/TG list 15, contact 16 (fixture has a 16-char contact). Counts: 1024 channels, 68 zones × 80 channels, 1024 contacts, 76 TG lists × 32 contacts.
  * Legacy round trip matches the fixture (ignoring CR) only because the fixture uses defaults for every column legacy hard-codes (DMR ID, talker alias, VOX, beep, eco, APRS, location, TS override); keep them as extras instead.
* TYT MD-UV380 CPS V2.41: only channels and contacts import/export; zones, scan lists, radio IDs, and TG lists must be entered by hand, so the driver is generate-only. Numeric enums (bandwidth 0/1/2 = 12.5/20/25 kHz, TOT in units of 15 s, power 0/1/2 = Low/Mid/High).
* Ailunce HD1 CPS v3.03: only Channels, Contacts, and Priority Contacts export; rows 1-2 of Channels are VFO A/B; `Tx Authority` appears twice as two different columns.

## Bandplan (default US, `crates/plungle-core/src/bandplan/us.json`)

* Reviewed 2026-12-12 against 47 CFR 97.301 (amateur edges), 95.2763 (MURS), 95.563/95.1763 (FRS/GMRS), fetched from the Cornell LII copy (eCFR blocked automated fetches). Corrections vs. legacy: 1.25m is 219-220 + 222-225 MHz (legacy had 219-225); MURS is five single frequencies (legacy ranges admitted non-channels like 151.850); added 2200m, 630m, 160m-12m HF bands, 60m segment 5.3515-5.3665, 13cm (2300-2310, 2390-2450), 5cm (5650-5925); added receive-only FM broadcast, aviation, marine VHF, NOAA weather as `other`.
* From memory, not verified against a source: repeater offsets (10m 100 kHz, 6m 0.5/1 MHz, 2m 600 kHz, 1.25m 1.6 MHz, 70cm 5 MHz, 33cm 12/25 MHz, 23cm 12/20 MHz, GMRS 5 MHz), the 97.303 notes (219-220 MHz restricted to fixed digital message forwarding), and the receive-only service edges (marked "from memory" in their `source`).
* FRS and GMRS are one band ("FRS/GMRS", service `gmrs`, 462.550-462.725 and 467.550-467.725, offset 5 MHz) so a GMRS repeater pair is offset-checked instead of flagged crossband.

## WebAssembly and dependencies

Verified 2026-12-12 by the Phase 1 spike (details and commands: `spike/FINDINGS.md`), in Node on the optimized release wasm; not yet in real browsers.

* Clock panic is real: `spreadsheet_ods::write_ods_buf` → `zip::write::FileOptions::default()` → `DateTime::default_for_write` → `time::OffsetDateTime::now_utc` → `SystemTime::now` panics on `wasm32-unknown-unknown`. spreadsheet-ods enables zip's `time` feature, which makes `FileOptions::default()` read the clock eagerly (setting `last_modified_time` doesn't avoid it). Fix: direct dependency `time = { version = "0.3", features = ["wasm-bindgen"] }` (reads JS `Date`; the module then needs wasm-bindgen glue). chrono is not involved. zip without its `time` feature never reads the clock.
* Pure-Rust stack works in wasm: `encoding_rs`, `csv`, `zip` 4.6 (deflate = flate2/zlib-rs + zopfli), `spreadsheet-ods` 0.25.1 (`read_ods_buf`/`write_ods_buf`). spreadsheet-ods 1.0.4 exists, untested.
* Size (`opt-level="z"`, LTO, 1 CGU, `panic="abort"`, `wasm-opt -Oz`): 1.05 MB / 475 KB gzip with ODS; 548 KB / 312 KB gzip without. ODS costs ~165 KB gzipped.
* `encoding_rs::encode` to Windows-1252 emits HTML numeric references (`&#937;`) for unmappable characters; the core must transliterate/replace itself. Windows-1252 decoding never fails, so binary input needs a NUL/control-character heuristic.
* A wasm panic leaves the instance unusable (`RuntimeError: unreachable`); recreate the worker.
* `wasm-opt` on current rustc output needs `--enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext --enable-mutable-globals --enable-reference-types`; build with `wasm-pack --no-opt` and run `wasm-opt` explicitly.
* Tooling installed 2026-12-12: `wasm32-unknown-unknown` target, wasm-pack 0.15.1 and binaryen 134 (Homebrew).
* `fixtures/opengd77_rt3s/basic/Channels.csv` is LF without BOM, although the legacy driver writes CRLF; check what the OpenGD77 CPS actually emits.

## Rewrite implementation notes (2026-12-12)

* `ops::import` runs the generic + bandplan validation; `ops::export` runs only the target-limit checks (`validate::validate_target`) so the conversion report doesn't repeat them. `ops::validate` runs both.
* CPS CSV is read with a small line-based parser (`drivers/csv_util.rs`), not the `csv` crate: CPSs write unquoted fields, and RFC 4180 quoting let a stray `"` in a name swallow every following row. A field is unquoted only when it is well-formed (`"a, b"`); other quotes stay as text. One record = one physical line.
* OpenGD77 reads all files from the folder holding `Channels.csv` (several such folders → warning, shortest path wins); unread CSVs → `F0003` info. Declared frequency ranges 127-178 / 380-564 MHz (wide, unverified); channels outside are left out with an error. Contacts/TG lists named "None" (any case) are renamed on write, because `None` means "no reference" in the CPS.
* A `Code`'s severity is a default; drivers lower it for minor cases (missing optional file/column → info/warning via `csv_util::with_severity`). Never raise it.
* Integration tests under `crates/*/tests/` need `#![allow(clippy::unwrap_used, ...)]`: `clippy.toml`'s allow-in-tests settings only cover `#[cfg(test)]` code.
* `opengd77_rt3s` driver decisions (details in `docs/radios/opengd77_rt3s.md`): writes CRLF (single `LINE_ENDING` constant) and Windows-1252, all six files always; `-W+` power reads as `Power::Default` + warning + extra so it round-trips; power written as highest level ≤ request (below 50 mW → P1, reported as higher); squelch `Disabled`/`Open`/`Closed` = default/0%/100%, others rounded to 5-95% in 5% steps; TOT written in 15 s steps 15-495, default/off → 0; bandwidths other than 12.5/25 kHz → next narrower; unmodeled columns stored as extras only when they differ from the CPS default; APRS.csv/DTMF.csv rows kept as codeplug extras; scan lists, radio IDs, talkgroup alert not written (info). Limits: 1024 channels, 15-char channel/zone/TG-list names, 16-char contacts, 68 zones × 80, 1024 contacts, 76 TG lists × 32; no frequency ranges declared (the fixture has 462 MHz channels). Assumed 24-column older `Channels.csv` = current minus APRS/Latitude/Longitude/Use location (unverified).
* `Timeout::Default` has no OpenGD77 equivalent and is written as 0 (no timeout), silently. Open question whether to report it.
* Wasm size with the OpenGD77 driver: 958 KB after `wasm-opt -Oz`, 470 KB gzipped (676 KB / 291 KB before any driver; the `csv` crate and driver code were dead-stripped until a driver used them). Worth profiling (e.g. `twiggy`) before adding more drivers.

## Legacy implementation notes (`src/`, reference only)

* Frequencies are fixed-point (`Frequency { freq_uhz: i64 }`, `src/frequency/`) to avoid float round-off; serialized with fixed decimals. Don't convert to `f64` and back when comparing or formatting.
* The bandplan is loaded from the current working directory: `./bandplan.json` (user override, gitignored), else `src/bandplan/default_bandplan.json`, else `./default_bandplan.json`. Verified 2026-12-11: running the binary from `tests/` fails with `Bandplan not found`, so `tests/roundtrip.sh` and `tests/compare.sh` (which `cd`-relative to `tests/`) fail unless a bandplan is present there; `tests/dump.sh` uses absolute paths but also depends on the caller's cwd.
* Intermediary format: chosen by `--format` or the output extension (`.json`, `.ods`, `.txt` = pretty text; default is text). ODS is write-only so far (`src/ods/`, channels sheet incomplete); reading ODS returns an empty codeplug.
* Pipeline: parse/read → `filter::filter_codeplug` (`--filter`, prefixes `c:`, `z:`, `tg:`, `tgl:`, ranges and `;` criteria) → `validate::validate_codeplug` (generic bandplan checks plus `RadioProperties` limits for the target model) → write/generate. `merge` writes to stdout only.
* `src/radios/qdmr_generic.rs` is not registered in `src/radios/mod.rs` and depends on `saphyr`, which is not in `Cargo.toml`.
* Baseline 2026-12-11: `cargo build` passes (warning: unused `toml` dependency), `cargo test` 15/15, ~300 clippy warnings, tree not `cargo fmt`-formatted.
