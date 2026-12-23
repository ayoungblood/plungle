# BACKLOG.md - plungle

Outstanding work that is **not** part of the current plan ([PLAN.md](PLAN.md)). Items are promoted to [REQUIREMENTS.md](REQUIREMENTS.md) (and planned) before implementation. When an item is done or dropped, remove it here; record anything learned in [CONTINUITY.md](CONTINUITY.md).

Rough priority: **P1** next after the current plan, **P2** wanted, **P3** possible.

## New drivers

| Driver / CPS | Radios | Priority | Notes |
|---|---|---|---|
| Motorola MOTOTRBO CPS 2.0 (`.ctb2`, `.xctb`) | MOTOTRBO radios on firmware R2.10 and later | P2 | CPS 16 `.ctb` files are PLAN.md Phase 8b (`mototrbo_cps16`). CPS 2.0 files are a different, newer format; the george-hopkins tools don't read them (codeplug issue #8). CPS 2.0 can also copy/paste channels and zones as clipboard XML (`<config><category name="Zone">`, see yl3im/motobm) and import contacts as CSV, an unencrypted route. |
| MOTOTRBO `.ctb` decryption (separate repository) | | P2 | Reimplement george-hopkins/codeplug-prepare (key from the CPS) and codeplug (decrypt, rebuild, sign) outside this repository, e.g. as a Rust tool; plungle must not include it (R-DRV-09). |
| CPEditor (MM7DBT) | Kydera CDR-300UV, Retevis RT73, Radioddity DB25-D, DB40-D, GD-8 | P1 | Branches `radios/cpeditor_radioddity`, `radios/radioddity_db25d`. |
| Alinco DJ-MD5T/TGP (port legacy `alinco_djmd5t`) | Alinco DJ-MD5T, DJ-MD5TGP | P3 | Deprioritized 2026-12-11. Legacy driver + fixtures; reuse the Anytone family module. |
| TYT MD-UV390 (port legacy `tyt_mduv390`) | TYT MD-UV390 | P3 | Deprioritized; qdmr/RadioFoundry cover this radio better. |
| Alinco | DJ-500, DR-MD500 | P3 | Branches `radios/alinco_dj-500`, `radios/alinco_drmd500`; likely the Anytone/Alinco family module. |
| Anytone family | D578UV, D168UV, other x78 variants | P2 | Check how far the `anytone_x78` dialect stretches; needs exports. Branch `radios/anytone_d878uv`. The `.rdt` drivers cover one revision each (see below). |
| Alinco DJ-MD5 `.rdt` | DJ-MD5T/TGP | P3 | Revision V1243 samples in `fixtures/alinco_dj-md5t/`; probably the Anytone `.rdt` layout with another tail; not examined. |
| Yaesu | FT-3D | P3 | Branch `radios/yaesu_ft3d`. |
| OpenRTX | radios supported by OpenRTX | P3 | Recommended for the MD-UV390 in its docs page. |

## Improved support for existing drivers

* **All**: research and record the encoding each CPS writes and accepts, with a non-ASCII fixture per CPS (P1).
* **All**: fill in unknown limits (`??` in `docs/radios/*.md`: scan list counts and sizes, talkgroup list counts and sizes, name lengths) from the CPS or manuals (P1).
* **All**: manual CPS import verification checklist per driver, results recorded in CONTINUITY.md (P1).
* **alinco_djmd5t** (when ported): verify power levels with a power meter (CSV `Low/Mid/High/Turbo` vs. manual 0.2/1/2.5/5 W; legacy mapped 1/2.5/5/7 W) (P3).
* **anytone_x78**: model more of the export (APRS, roaming, optional settings, receive group call lists, encryption flags, talker alias); decide which belong in the shared model and which stay driver-specific (P2).
* **radiofoundry**: support RadioFoundry's other channel kinds (P25, P25 trunked, NXDN, YSF, DMR AES, DMR Tier III trunked) and their systems, instead of reading them as plain FM/DMR channels with a warning. Needs a model for these modes and for trunked systems; `fixtures/radiofoundry/modes.yaml` has one of each (P2).
* **opengd77_rt3s**: TS override on contacts, talker alias columns, APRS, location, VOX/beep/eco columns (P2); verify on other OpenGD77 radios (P3).
* **chirp_generic**: test against real CHIRP imports; the less common tone/cross modes (P2).
* **anytone_x78**: verify on the CPS that a partial package (six modeled files plus `.LST`) imports, whether the `.LST` is needed, Turbo = 7 W, the 220-225 MHz and 480 MHz range limits, and the list sizes (P1). D578UV: its real wattage per power level, then a dialect with its own levels; until then output for the 578 layout warns that power is chosen from D878UV wattages (P2).
* **anytone `.rdt`** (P1): open a converted and a round-tripped file of each model in its CPS; more revisions (each CPS release changes the layout; a sample per release is needed); what section A (8-byte records, 18 in the RMHAM samples), section G and the analog address book records hold; whether the CPS accepts section A empty; power wattages for the D578UV, D868UV, D168UV. Model the scan list timing and zone A/B channels once the model has them.
* **Shared driver helpers**: name fitting, group planning, and report helpers are duplicated in `opengd77.rs`, `anytone/write.rs`, `anytone/rdt/write.rs`, and `chirp.rs`; move them to a shared module once the three drivers settle (P2).
* **Shared CSV helpers (opengd77 and ailunce_hd1)**: `directory_of`, `join_path`, `shorten`, `list_some`, `make_unique`, `fit_names`, the row reader's `soft`/`skip`, `load_table`/`load_optional` and `extra` are near-duplicated in `opengd77.rs` and `ailunce_hd1.rs`. `ailunce_hd1.rs` also has its own `report_unknown_columns`, which differs from `csv_util`'s (its message says values are ignored). Move them into `csv_util` or a shared module (P2).
* **wasm size**: 624 KB gzipped after Phase 7 (588 KB after Phase 6, 521 KB after Phase 5, 470 KB before); re-measure after the Phase 8 drivers (qdmr YAML parser, three new drivers) and profile (`twiggy`) (P2).
* **Model**: improved scan list support (priority channels, per-channel scan list vs. skip flags across CPSs) (P1); DMR ID per channel and multiple radio IDs (P2); analog features (DTMF, 2-tone, 5-tone), APRS settings, roaming (P3).

## Features

* **ODS (spreadsheet) shared format**: read/write the codeplug as one sheet per item kind for hand editing, errors reported by sheet/row/column. Deferred 2026-12-12 (not needed now). Works in wasm with `spreadsheet-ods` 0.25.1 + `time` feature `wasm-bindgen`; adds ~165 KB gzipped (CONTINUITY.md) (P3).

* **Graphical bandplan editor** in the web page: view bands on a frequency axis, add/edit/remove bands and offsets, validate live, download the result (P1).
* **Built-in bandplans for other regions** (IARU Regions 1/2/3, country variants) selectable in settings (P2).
* **Regular-expression find and replace** in names, if wildcards and plain text (Phase 7) turn out not to be enough (P3).
* **Saved selections** in the web page (name a selection, reuse it, download/upload its JSON) (P2).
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
