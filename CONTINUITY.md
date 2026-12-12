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
* Unmerged driver work lives on `radios/*` branches (alinco_dj-500, alinco_drmd500, anytone_d878uv, cpeditor_radioddity, motorola_xpr7550, qdmr_generic, radioddity_db25d, yaesu_ft3d).

## CPS formats

* Anytone and Alinco (same OEM lineage, nearly identical formats): "Export All" writes one CSV per table plus a `.LST` index. All fields quoted (`QuoteStyle::Always`), CRLF. Power `[Low, Mid, High, Turbo]` in CSV; Anytone ≈ 1/2.5/5/7 W; Alinco CPS UI shows `[Small, Low, Mid, High]` (manual: 0.2/1/2.5/5 W), but `alinco_djmd5t` currently parses Turbo/High/Mid/Low as 7/5/2.5/1 W like Anytone; unverified with a power meter. Analog channels still carry a DMR contact (the first digital contact). "Busy Lock/TX Permit" is one column holding the union of the analog Busy Lock (`Off, Repeater, Busy`) and digital TX Permit (`Always, ChannelFree, Different Color Code, Same Color Code`) options; defaults `Off` analog / `Always` digital.
* Alinco: contact ID lists are `|`-separated and double-quoted inside an already-quoted field; the `csv` crate writes triple quotes, so the driver post-processes the file to collapse them.
* OpenGD77: frequencies zero-padded to 5 decimals; analog-only columns are blank for digital channels and vice versa. Power `Master, P1..P9, -W+` = default, 50 mW, 250 mW, 500 mW, 750 mW, 1, 2, 3, 4, 5 W, user-set (`-W+` may be ~6 W or < 50 mW). TOT 15-495 s, 0 = infinite. A channel uses either `Contact` or `TG List`, the other is `None`. TG lists hold up to 32 contacts.
* CHIRP: a single CSV. TX frequency is encoded by `Duplex` (`+`/`-` offset, `split` = Offset is the TX frequency, `off` = RX only). Tones use Tone mode (`Tone`, `TSQL`, `DTCS`, `Cross`) plus `CrossMode`; only those four modes are supported.
* TYT MD-UV380 CPS V2.41: only channels and contacts import/export; zones, scan lists, radio IDs, and TG lists must be entered by hand, so the driver is generate-only. Numeric enums (bandwidth 0/1/2 = 12.5/20/25 kHz, TOT in units of 15 s, power 0/1/2 = Low/Mid/High).
* Ailunce HD1 CPS v3.03: only Channels, Contacts, and Priority Contacts export; rows 1-2 of Channels are VFO A/B; `Tx Authority` appears twice as two different columns.

## Implementation notes

* Frequencies are fixed-point (`Frequency { freq_uhz: i64 }`, `src/frequency/`) to avoid float round-off; serialized with fixed decimals. Don't convert to `f64` and back when comparing or formatting.
* The bandplan is loaded from the current working directory: `./bandplan.json` (user override, gitignored), else `src/bandplan/default_bandplan.json`, else `./default_bandplan.json`. Verified 2026-12-11: running the binary from `tests/` fails with `Bandplan not found`, so `tests/roundtrip.sh` and `tests/compare.sh` (which `cd`-relative to `tests/`) fail unless a bandplan is present there; `tests/dump.sh` uses absolute paths but also depends on the caller's cwd.
* Intermediary format: chosen by `--format` or the output extension (`.json`, `.ods`, `.txt` = pretty text; default is text). ODS is write-only so far (`src/ods/`, channels sheet incomplete); reading ODS returns an empty codeplug.
* Pipeline: parse/read → `filter::filter_codeplug` (`--filter`, prefixes `c:`, `z:`, `tg:`, `tgl:`, ranges and `;` criteria) → `validate::validate_codeplug` (generic bandplan checks plus `RadioProperties` limits for the target model) → write/generate. `merge` writes to stdout only.
* `src/radios/qdmr_generic.rs` is not registered in `src/radios/mod.rs` and depends on `saphyr`, which is not in `Cargo.toml`.
* Baseline 2026-12-11: `cargo build` passes (warning: unused `toml` dependency), `cargo test` 15/15, ~300 clippy warnings, tree not `cargo fmt`-formatted.
