# plungle web

The static front-end of plungle: converts radio codeplugs in the browser. The Rust core runs as WebAssembly inside a Web Worker; this directory is vanilla TypeScript built with Vite (no UI framework). Nothing is uploaded anywhere.

## Layout

| Path | Purpose |
|---|---|
| `index.html` | Page skeleton: header notices, the three steps, settings |
| `src/main.ts` | State and wiring: load, review, convert, settings |
| `src/engine.ts`, `src/worker.ts`, `src/protocol.ts` | Typed calls to the wasm worker; the worker is recreated after a crash (R-ROB-04) |
| `src/types.ts` | TypeScript mirror of the JSON the wasm API returns (keep in sync with `plungle-core`) |
| `src/files.ts` | File, folder, zip, and drag-and-drop (recursive folder) collection |
| `src/review.ts`, `src/diagnostics-panel.ts`, `src/report.ts` | Tables, diagnostics panel, text/CSV reports |
| `src/markdown.ts` | Renders driver instructions (Markdown subset) without `innerHTML` |
| `src/pkg/` | Generated wasm package (git-ignored), built by `../scripts/build-wasm.sh` |
| `scripts/smoke.mjs` | Node smoke test of the built wasm |

Text from files, diagnostics, or the wasm module is only ever inserted with `textContent` or DOM building, never `innerHTML`.

## Build and run

Prerequisites: Node 22+, Rust with the `wasm32-unknown-unknown` target, `wasm-pack`, and `wasm-opt` (binaryen; `brew install wasm-pack binaryen`).

```
./scripts/build-wasm.sh      # repo root: builds web/src/pkg/ (also: npm run wasm)
cd web
npm install
npm run dev                  # dev server with hot reload
npm run build                # type-check, then static build into web/dist/
npm run preview              # serve web/dist/ locally
npm run typecheck
npm run smoke                # runs the built wasm in Node (needs build-wasm.sh first)
```

Rebuild the wasm after changing Rust code. `web/dist/` can be served from any sub-path (`base: "./"`), which is how GitHub Pages serves a project site.

## Wasm API (`crates/plungle-wasm`)

Results are JSON strings (shapes in `src/types.ts`); user errors come back as diagnostics, never exceptions.

* `version()`, `formats()` (drivers plus `plungle_json`), `default_bandplan()`, `check_bandplan(bytes)`
* `new Upload()`, `upload.add_file(path, bytes)`, `upload.import(options_json, bandplan_json)`: unzip, detect, read, validate
* `export_codeplug(codeplug_json, target)` returns an `ExportResult` with `meta()` (name, is_zip, diagnostics) and `bytes()`; multi-file outputs are always one zip

## Manual browser test checklist

Automated checks cover the wasm (`npm run smoke`, `cargo test`); the page itself needs a person with real browsers. Run in Chrome, Firefox, Safari (and Edge if possible), after `npm run build && npm run preview`.

Load
- [ ] Page loads; header shows the version; the safety notice and privacy note are visible
- [ ] Choose files: a plungle `.json` file is detected as "plungle JSON"; counts and tables appear
- [ ] Choose folder: a CPS export folder (use a folder from `fixtures/` once drivers exist) lists its files
- [ ] Choose zip: same files as the folder
- [ ] Drag and drop a folder (including a nested one), loose files, and a zip onto the page
- [ ] Format dropdown: detected format is preselected; changing it re-reads the files
- [ ] Encoding dropdown: a Windows-1252 and a UTF-16 file with accented names (e.g. "Café") read correctly after selecting the encoding
- [ ] The selected driver's export instructions show as paragraphs and lists

Review
- [ ] Counts match the CPS; frequencies are in MHz; channel details (tones, DMR slot/color code/talkgroup) look right
- [ ] Zones, talkgroups, talkgroup lists, scan lists, radio IDs open and show names
- [ ] A file with a problem shows diagnostics grouped by severity then item; filters and search work; code links open the right section of `docs/diagnostics.md`
- [ ] Download report (text) and (CSV) open correctly in an editor and spreadsheet

Convert
- [ ] Target list has every driver that can generate plus plungle JSON; import instructions show
- [ ] Convert shows the conversion report; Download saves `<source>-<target>.zip` (multi-file) or the single file
- [ ] A result with errors shows the confirmation checkbox, and Download stays disabled until it is checked
- [ ] The zip contains the driver files and `README.txt`; the target CPS accepts the files

Settings
- [ ] Upload a valid bandplan: name changes, loaded codeplug is re-validated; reload the page and it is remembered
- [ ] Upload an invalid bandplan (garbage JSON): errors shown, previous bandplan kept
- [ ] Reset to default; Download default bandplan saves JSON

Robustness and accessibility
- [ ] Drop a binary file (e.g. a PNG): diagnostics, no crash
- [ ] Tab through the whole page with the keyboard: focus is always visible, every control works, tables scroll with the arrow keys
- [ ] Screen reader announces status messages (Reading..., Read N channels, Converted...)
- [ ] 375 px wide (browser responsive mode): no horizontal page scroll
- [ ] System light and dark themes both look right
- [ ] Works offline after one load (disconnect, reload)
- [ ] Network tab shows no requests carrying file contents, and no third-party requests
