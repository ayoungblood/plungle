# Phase 1 spike findings (2026-12-12)

Throwaway feasibility test for PLAN.md Phase 1. Results are carried into CONTINUITY.md ("WebAssembly and dependencies"); delete `spike/` once Phase 2 is scaffolded.

## Result

All Phase 1 risks except real-browser behavior are retired. Verified by running the release wasm (after `wasm-opt -Oz`) in Node against `fixtures/opengd77_rt3s/basic` and synthetic inputs, plus native `cargo test` (3 tests). No real browser was used.

| Item | Status |
|---|---|
| Clock panic in zip/ODS | Reproduced, fixed with `time = { version = "0.3", features = ["wasm-bindgen"] }` |
| ODS write + read back (`write_ods_buf`/`read_ods_buf`) | OK, 18/18 channels |
| zip write/read in memory, CRLF output | OK, 6 files round trip; uploaded zip parses the same 18 channels |
| encoding_rs: Windows-1252 fallback, UTF-8, UTF-16LE BOM | OK |
| csv parsing of OpenGD77 `Channels.csv` | OK, 18 channels |
| Bad input (garbage, garbage/truncated zip, empty file) | Diagnostics only, no trap (not fuzzed) |
| zip path traversal guard (`..`, `/abs`, `C:/x`) | OK (native test) |
| Vite + TS page with worker, file/folder/zip/drag-drop upload, downloads | Builds and type-checks; not exercised in a browser |

## Clock panic

`spreadsheet_ods::write_ods_buf` → `zip::write::FileOptions::default()` → `zip::types::DateTime::default_for_write` → `time::OffsetDateTime::now_utc` → `SystemTime::now` → panic `time not implemented on this platform`. spreadsheet-ods enables zip's `time` feature; with it on, `FileOptions::default()` reads the clock eagerly, so setting `last_modified_time` explicitly does not help. chrono is not involved (no clock calls in spreadsheet-ods). Adding `time` with `wasm-bindgen` makes it read JS `Date`. Without zip's `time` feature (no ODS), zip never touches the clock. Our own zips use a fixed 1980 timestamp for reproducible output.

## Sizes (bytes; `opt-level="z"`, LTO, 1 CGU, `panic="abort"`)

| Build | raw | `wasm-opt -Oz` | gzip of optimized |
|---|---|---|---|
| with ODS | 1,785,701 | 1,048,977 | 475,196 |
| without ODS | 775,142 | 548,229 | 311,708 |

## Notes for the real implementation

* `encoding_rs` encoding to Windows-1252 replaces unmappable characters with HTML numeric references (`&#937;`); the core needs its own transliterate-or-`?` step with a diagnostic.
* Windows-1252 decoding never fails (WHATWG mapping), so binary garbage decodes silently; use a control-character/NUL heuristic to warn.
* The OpenGD77 fixture `Channels.csv` is LF, no BOM (the CPS writes CRLF per the legacy driver; check which the CPS really emits).
* A wasm panic leaves the instance unusable (`RuntimeError: unreachable`); the page must terminate and recreate the worker.
* `wasm-pack --no-opt` plus explicit `wasm-opt -Oz --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext --enable-mutable-globals --enable-reference-types` (newer rustc output needs these features).
* spreadsheet-ods 1.0.4 exists; the spike used 0.25.1. Evaluate 1.x in Phase 2.
* Tools: wasm-pack 0.15.1, binaryen 134 (Homebrew), wasm-bindgen 0.2.130, rustc 1.100.1, node 26.14, vite 6.4.6, TypeScript 5.9.3.

## Not verified

Real browsers (Chrome, Firefox, Safari): worker + wasm loading, folder picker, folder drag-and-drop, downloads, sub-path deployment. Large inputs, non-ASCII names inside zips. The ODS was not opened in LibreOffice/Excel.

## Commands

```
./build.sh                    # --no-default-features drops ODS
node node-test.mjs            # exits 1 on failure or trap; writes out/{out.json,out.ods,out.zip}
(cd plungle-spike && cargo test)
cd web && npm install && npm run dev    # manual browser test; run ./build.sh first
```

Manual browser test: open the dev URL in Chrome, Firefox, and Safari; pick and drag-drop `fixtures/opengd77_rt3s/basic` (expect 6 files, UTF-8, 18 channels, ODS 18, zip 6, no errors); upload a zip of it; download the zip (CRLF), ODS (open in LibreOffice), and JSON; try a Windows-1252 and a UTF-16 `Channels.csv` with "Café ñ"; drop a binary file (diagnostics, no crash).
