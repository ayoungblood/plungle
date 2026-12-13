# BACKLOG.md - plungle

Outstanding work that is **not** part of the current plan ([PLAN.md](PLAN.md)). Items are promoted to [REQUIREMENTS.md](REQUIREMENTS.md) (and planned) before implementation. When an item is done or dropped, remove it here; record anything learned in [CONTINUITY.md](CONTINUITY.md).

Rough priority: **P1** next after the current plan, **P2** wanted, **P3** possible.

## New drivers

| Driver / CPS | Radios | Priority | Notes |
|---|---|---|---|
| qdmr native (extensible YAML codeplug) | every radio qdmr supports: many Radioddity, TYT, Retevis, Anytone, Baofeng, BTECH, Kydera, ... | planned (PLAN.md Phase 8) | One driver covers a large number of radios. Format notes for qdmr 0.11.2 in `legacy/src/radios/qdmr_generic.rs`; branch `radios/qdmr_generic` (WIP read/write). Supersedes the TYT MD-UV390 CPS driver. Spec mirror: https://radiofoundry.org/docs/spec/qdmr-yaml.html. |
| RadioFoundry | open firmware (MIT) for TYT MD-380/MD-UV380/MD-9600, Retevis RT3S/RT90/RT10, Baofeng DM-32UV/DM-1701/DM-1801 Pro, Radioddity DB25-D PRO; Anytone, GD-77 family and others in progress | planned (PLAN.md Phase 8) | https://radiofoundry.org/, repo https://github.com/radiofoundry/radiofoundry. Its editor reads/writes qdmr YAML today, so the qdmr driver covers it first; its own native codeplug format is a draft ("not built yet", https://radiofoundry.org/docs/spec/codeplug-native.html). Add a dedicated driver once the native format exists. Checked 2026-12-12. |
| Motorola MotoTRBO CPS 2.0 | XPR7550 / XPR7550e first, then other MotoTRBO radios (XPR6550, ...) | P1 | Branch `radios/motorola_xpr7550` (WIP, 2025-06): `.ctb` codeplug decoded to XML, partial parse of channels and talkgroups, write stubbed; fixture `basic.ctb` + decoded XML and helper scripts to explode/sort the XML. |
| CPEditor (MM7DBT) | Kydera CDR-300UV, Retevis RT73, Radioddity DB25-D, DB40-D, GD-8 | P1 | Branches `radios/cpeditor_radioddity`, `radios/radioddity_db25d`. |
| Alinco DJ-MD5T/TGP (port legacy `alinco_djmd5t`) | Alinco DJ-MD5T, DJ-MD5TGP | P3 | Deprioritized 2026-12-11. Legacy driver + fixtures; reuse the Anytone family module. |
| TYT MD-UV390 (port legacy `tyt_mduv390`) | TYT MD-UV390 | P3 | Deprioritized; qdmr/RadioFoundry cover this radio better. |
| Ailunce HD1 (port legacy `ailunce_hd1`) | Ailunce HD1 | planned (PLAN.md Phase 8) | CPS exports only channels and contacts. |
| Alinco | DJ-500, DR-MD500 | P3 | Branches `radios/alinco_dj-500`, `radios/alinco_drmd500`; likely the Anytone/Alinco family module. |
| Anytone family | D578UV, D168UV, other x78 variants | P2 | Check how far the `anytone_x78` dialect stretches; needs exports. Branch `radios/anytone_d878uv`. |
| Yaesu | FT-3D | P3 | Branch `radios/yaesu_ft3d`. |
| OpenRTX | radios supported by OpenRTX | P3 | Recommended for the MD-UV390 in its docs page. |

## Improved support for existing drivers

* **All**: research and record the encoding each CPS writes and accepts, with a non-ASCII fixture per CPS (P1).
* **All**: fill in unknown limits (`??` in `docs/radios/*.md`: scan list counts and sizes, talkgroup list counts and sizes, name lengths) from the CPS or manuals (P1).
* **All**: manual CPS import verification checklist per driver, results recorded in CONTINUITY.md (P1).
* **alinco_djmd5t** (when ported): verify power levels with a power meter (CSV `Low/Mid/High/Turbo` vs. manual 0.2/1/2.5/5 W; legacy mapped 1/2.5/5/7 W) (P3).
* **anytone_x78**: model more of the export (APRS, roaming, optional settings, receive group call lists, encryption flags, talker alias); decide which belong in the shared model and which stay driver-specific (P2).
* **opengd77_rt3s**: TS override on contacts, talker alias columns, APRS, location, VOX/beep/eco columns (P2); verify on other OpenGD77 radios (P3).
* **chirp_generic**: test against real CHIRP imports; the less common tone/cross modes (P2).
* **anytone_x78**: verify on the CPS that a partial package (six modeled files plus `.LST`) imports, whether the `.LST` is needed, Turbo = 7 W, the 220-225 MHz and 480 MHz range limits, and the list sizes (P1). D578UV: its real wattage per power level, then a dialect with its own levels; until then output for the 578 layout warns that power is chosen from D878UV wattages (P2).
* **Shared driver helpers**: name fitting, group planning, and report helpers are duplicated in `opengd77.rs`, `anytone/write.rs`, and `chirp.rs`; move them to a shared module once the three drivers settle (P2).
* **wasm size**: 588 KB gzipped after Phase 6 (521 KB after Phase 5, 470 KB before); profile (`twiggy`) before Phase 8 adds three more drivers (P2).
* **ailunce_hd1** (Phase 8): contacts and priority contacts mapping, the duplicated `Tx Authority` column.
* **Model**: improved scan list support (priority channels, per-channel scan list vs. skip flags across CPSs) (P1); DMR ID per channel and multiple radio IDs (P2); analog features (DTMF, 2-tone, 5-tone), APRS settings, roaming (P3).

## Features

* **ODS (spreadsheet) shared format**: read/write the codeplug as one sheet per item kind for hand editing, errors reported by sheet/row/column. Deferred 2026-12-12 (not needed now). Works in wasm with `spreadsheet-ods` 0.25.1 + `time` feature `wasm-bindgen`; adds ~165 KB gzipped (CONTINUITY.md) (P3).

* **Graphical bandplan editor** in the web page: view bands on a frequency axis, add/edit/remove bands and offsets, validate live, download the result (P1).
* **Built-in bandplans for other regions** (IARU Regions 1/2/3, country variants) selectable in settings (P2).
* **Criteria selection in the editor**, built on the Phase 7 selection model (PLAN.md, Filtering and Selection): select by band, mode, zone, name pattern; rename with patterns (find and replace in names) (P1). Explicit selection, bulk edit, and sorting are in the Phase 6 editor.
* **Merge in the web page**: load several codeplugs side by side in the Load tab and combine them into the working copy, with conflict resolution instead of first-wins. The Phase 6 Load tab is built around a list of sources for this (P1).
* **General settings model** (radio name, intro lines, default squelch/power, and similar) mapped by the drivers and edited in the editor's Config tab (P2).
* **Clipboard in the editor**: copy cells as TSV and paste ranges from a spreadsheet, parsed by the core (P2).
* **Codeplug diff**: compare two codeplugs (or before/after conversion) item by item (P2).
* **Name abbreviation rules** for short name limits (user-defined substitutions applied before truncation) (P3).
* **Repeater directory import** (e.g., RepeaterBook export) as a source (P3).
* **Offline install (PWA)** of the web page (P3).
* **TUI** for editing codeplugs (P3; probably superseded by the Phase 6 web editor).
* **Localization** of the web page (P3).

## Infrastructure and release

* Precompiled CLI binaries for macOS, Linux, and Windows on releases (P1).
* Custom domain for the web page instead of the GitHub Pages project URL (P3).
* Error reporting without telemetry: a "report a problem" link that opens a prefilled GitHub issue with the bug report text (no automatic upload) (P2).

## Legacy issues (do not carry into the rewrite)

Known problems in the legacy code, kept here so the rewrite doesn't repeat them; delete with `legacy/`.

* The bandplan is loaded from the working directory; `tests/roundtrip.sh` and `tests/compare.sh` fail when run from `tests/`.
* `merge` always writes to stdout; `qdmr_generic.rs` is not registered and depends on a crate that isn't in `Cargo.toml`.
* Unknown-model messages list drivers in random (HashMap) order.
