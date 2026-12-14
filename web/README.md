# plungle web

The static front-end of plungle: converts radio codeplugs in the browser. The Rust core runs as WebAssembly inside a Web Worker; this directory is vanilla TypeScript built with Vite (no UI framework). Nothing is uploaded anywhere.

## Layout

| Path | Purpose |
|---|---|
| `index.html` | Page skeleton: header notices and Settings menu, Load/Export tabs, editor area; restores appearance before paint |
| `src/main.ts` | Shared state and wiring: status, busy locking, error banner, bandplan and saved-copy settings, recovery after a lost worker |
| `src/editor/` | The page's modules: `store.ts` (client mirror of the session), `editor.ts` (tabs), `kind-view.ts` (a grid bound to the store: sort, filter, commands), `kind-toolbar.ts`, `filter.ts` (quick filter), `add-form.ts`, `bulk-form.ts`, `item-form.ts` (side panel / phone dialog), `members.ts` (zone, scan list, talkgroup list members), `group-picker.ts` ("Add to zone..."), `dialogs.ts`, `field-control.ts` (input for a field by type), `config-tab.ts`, `problems.ts`, `toolbar.ts` (undo/redo, check target, notices), `load-tab.ts`, `merge-dialog.ts` (replace-or-merge question, conflict table, merge notice), `sources.ts` (list of sources), `export-tab.ts`, `autosave.ts` (IndexedDB), `top-tabs.ts`, `context.ts` |
| `src/grid/` | The virtualized, editable grid component |
| `src/theme.css`, `src/style.css`, `src/appearance.ts` | Lilac/Plex tokens and local fonts, shared styling for every view/dialog, saved theme and density controls |
| `src/engine.ts`, `src/worker.ts`, `src/protocol.ts` | Typed calls to the wasm worker; the worker is recreated after a crash (R-ROB-04) |
| `src/types.ts`, `src/editor-types.ts` | TypeScript mirror of the JSON the wasm API returns (keep in sync with `plungle-core`) |
| `src/files.ts` | File, folder, zip, and drag-and-drop (recursive folder) collection |
| `src/file-table.ts`, `src/diagnostics-panel.ts`, `src/report.ts` | Files table, diagnostics panel, text/CSV reports |
| `src/markdown.ts` | Renders driver instructions (Markdown subset) without `innerHTML` |
| `src/pkg/` | Generated wasm package (git-ignored), built by `../scripts/build-wasm.sh` |
| `scripts/smoke.mjs` | Node smoke test of the built wasm |
| `scripts/ui-smoke.mjs` | Production-page smoke test in isolated headless Chrome (no browser-test dependency) |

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
npm run smoke:ui             # after build: appearance, responsive grids/dialogs, edit/undo, export
```

Rebuild the wasm after changing Rust code. `web/dist/` can be served from any sub-path (`base: "./"`), which is how GitHub Pages serves a project site.

The UI uses the shared **Lilac** palette and **IBM Plex Sans / Sans Condensed / Mono** typefaces, bundled locally through Fontsource (including the available language subsets). No font CDN or third-party request is needed. Controls use stronger outlines for contrast; safety and privacy notices remain visible.

**Settings** in the header contains **Dark / Light** and **Compact / Comfy**, plus expandable bandplan and saved-working-copy controls. Dark and compact are the defaults; appearance is remembered independently of codeplugs in `localStorage`. Invalid or unavailable storage falls back safely, and blocked writes still allow changes for the current visit. Touch devices use larger controls and grid rows in either density mode. Appearance changes do not reset the working copy, selection, or undo history.

Less frequent per-tab actions live under **More** (Move, group membership, Select matching, Find and replace, and the duplication membership option). The browser smoke test uses the installed Chrome on macOS or `google-chrome` elsewhere; set `CHROME_BIN` to use another Chromium executable.

## Wasm API (`crates/plungle-wasm`)

Results are JSON strings (shapes in `src/types.ts` and `src/editor-types.ts`); user errors come back as diagnostics, never exceptions.

* `version()`, `formats()` (drivers plus `plungle_json`), `default_bandplan()`, `check_bandplan(bytes)`
* `new Upload()`, `upload.add_file(path, bytes)`, `upload.import(options_json, bandplan_json)`: unzip, detect, read, validate. Returns a `SessionResult`: `meta()` is the `ImportResponse` JSON (no codeplug body), `take_session()` the `EditorSession` (once; `undefined` if the import failed).
* `EditorSession` holds the working copy inside the wasm module; the page never sees the codeplug. Other ways in: `EditorSession.new_empty(bandplan_json)` and `EditorSession.open_json(text, bandplan_json)`, both returning a `SessionResult` (`meta()` = `{diagnostics}`). Methods, all returning JSON strings unless noted:
  * `update()`, `apply(edit_json)`, `undo()`, `redo()`, `set_check_target(target)`, `set_bandplan(bandplan_json)` return an `EditorUpdate` (`applied?`, `delta`, `validation`, `can_undo`, `can_redo`). `delta` holds only the rows changed since the previous update (the first call returns everything), so use the same session for every call and apply each update in order. A refused or unreadable edit, unknown check target, or unusable bandplan changes nothing and says why in `applied.diagnostics` (`applied.ok` false).
  * `select(selection_json)` returns `{ids, diagnostics}` (an invalid or unreadable selection gives no ids and an error); `bands()` the bandplan's band names (for the `band` criterion)
  * Merging: import the incoming files with `Upload` as usual (the resulting `EditorSession` is the staged codeplug, never edited), then `session.conflicts(staged)` returns a `Conflict[]` array and `session.merge(staged, options_json)` an `EditorUpdate` (`applied.created`, merge report in `applied.diagnostics`; one undo step; unreadable options change nothing)
  * `fields()` (columns of every kind), `sorted_ids(kind, field, descending)`, `save_json()` (plungle JSON text, for Save and autosave)
  * `export(target)` returns an `ExportResult` with `meta()` (name, is_zip, diagnostics) and `bytes()`; it exports the session's codeplug, and multi-file outputs are always one zip

The worker (`src/worker.ts`) keeps one session, plus at most one staged incoming codeplug (`stageImport` replaces it, `mergeStaged` and `discardStaged` drop it, and opening another working copy drops it too); `import`, `newEmpty`, and `openJson` replace it on success, and the other session calls fail with an `InputReadError` while there is none. `Calls` in `src/protocol.ts` lists every op with its argument and result types. If the worker crashes or is cancelled while it holds a session, the engine restarts it and calls `engine.onSessionLost(reason)`; the page reopens its last autosave with `openJson`.

## Manual browser test checklist

Automated checks cover the wasm (`npm run smoke`, `cargo test`); the page itself needs a person with real browsers. Run in Chrome, Firefox, Safari (and Edge if possible), after `npm run build && npm run preview`.

Load
- [ ] Page loads; header shows the version; the safety notice and privacy note are visible; Export is disabled until a codeplug is open
- [ ] Choose files: a plungle `.json` file is detected as "plungle JSON" and opens in the editor
- [ ] Choose folder: a CPS export folder (use a folder from `fixtures/`) lists its files; the editor opens with the channels
- [ ] Choose zip: same files as the folder
- [ ] Drag and drop a folder (including a nested one), loose files, and a zip onto the page
- [ ] Format dropdown: detected format is preselected; changing it re-reads the files
- [ ] Encoding dropdown: a Windows-1252 and a UTF-16 file with accented names (e.g. "Café") read correctly after selecting the encoding
- [ ] The selected driver's export instructions show as paragraphs and lists
- [ ] New empty codeplug opens an editor with empty tabs
- [ ] With unsaved edits, loading files, New empty, and Restore each ask for confirmation first; Cancel changes nothing
- [ ] Clicking the selected Load/Export tab collapses the top area; clicking a tab opens it again; Left/Right arrows move between the tabs

Editor
- [ ] Tabs show counts and problem badges (errors, warnings); Left/Right/Home/End move between tabs; grids are built only when their tab is first opened
- [ ] Edit a cell (type, Enter, F2, double-click); a bad value ("abc" as a frequency) keeps the editor open with the message; Escape cancels; Backspace does not delete a row (Delete does); a stray key on Mode opens the list, and clicking away changes nothing unless a value was picked
- [ ] Undo, Redo, Ctrl/Cmd+Z, Ctrl/Cmd+Shift+Z, Ctrl/Cmd+Y work (not while typing in a cell editor); the buttons enable and disable correctly
- [ ] Changing a channel's mode shows a notice listing what was dropped, with Undo and Dismiss; the notice is announced by a screen reader
- [ ] Delete removes the selected (or focused) rows; references removed from zones are listed in a notice, and Undo restores them
- [ ] Toolbar: Add... (inline error for a bad frequency; the new row is inserted after the focused row, selected, and scrolled into view), Duplicate (membership option under More), Delete, Open; buttons disable when nothing is selected; the count reads "N selected"; Ctrl/Cmd+D duplicates (not while typing in a field)
- [ ] Edit selected...: fields show the shared value or "(mixed)"; only changed fields are applied; a mode change plus other fields in one go applies the mode first; one notice lists everything (dropped values, skipped items); each changed field is a separate Undo step
- [ ] Item form (# button, Shift+Enter, Open): side panel on wide screens, full-screen dialog at 390 px; focus moves to the first field, Escape/Close returns it to the row; bad value shows a message under the field; changing Mode shows or hides fields; Previous/Next; the item's problems are listed
- [ ] Quick filter: text (case-insensitive, any cell) and FM/AM/DMR chips narrow the rows; "Showing X of Y"; Escape in the box clears it; it composes with a column sort; rows the filter hides are deselected, so Delete, Duplicate, bulk edit, and Ctrl+Enter only affect visible rows
- [ ] Select matching... (toolbar, Ctrl/Cmd+Shift+F): criteria rows (Not, field, operator, value; Position, Band, In zone/scan list/talkgroup list), All/Any, live count; a bad value (e.g. "abc" as a frequency) shows the core's message and disables the buttons; Select, Add to selection, Show only these (the filter line says "(selection)", Clear filter restores all); matches hidden by a quick filter are counted in the dialog and Select clears that filter; reopening shows the last form of that tab; fully usable by keyboard and at 390 px
- [ ] Find and replace...: Find, Replace with, Match case, scope (Selected rows or All visible rows), preview of the first 20 renames; Replace is one Undo step with a notice per renamed item; a replacement that leaves a name empty is refused inline and the dialog stays open
- [ ] Reorder: drag the # cell or Alt+Up/Down moves rows (only when the view is neither sorted nor filtered); Move > To top / To bottom / To position...; Sort then "Make this the channel order" rewrites the order (one Undo step) and clears the sort
- [ ] Zones, Scan lists, Talkgroup lists: selecting (or focusing) one shows its members; Up/Down/Remove buttons keep the focus on the same button; "Add channels..." filter and checkboxes append in codeplug order; a screen reader announces each change
- [ ] Channels: "Add to zone..." and "Add to scan list..." (existing group, or New with a name); Talkgroups: "Add to talkgroup list..."
- [ ] Config tab: Radio IDs toolbar works like the others
- [ ] Sorting by a column header shows "Sorted by ... Clear sort"; the codeplug order and the # column are unchanged
- [ ] "Check against" a driver adds limit problems (for example too many channels); None removes them
- [ ] Problems tab: grouped, filterable; Show jumps to the item's tab and cell
- [ ] Config tab: radio IDs grid, source, files with encodings, driver-specific data summary
- [ ] Merge: with a codeplug open, choosing or dropping files asks "Replace the working copy" or "Merge into the working copy" (Cancel focused; Escape cancels). Replace works as before (unsaved-changes confirm). Merge reads the files without changing anything, then shows the problems found, "N new items, M conflicts, K identical", "Resolution for all conflicts", and a table (kind, name, existing, incoming, differences, resolution per row; Combine only for zones, scan lists, talkgroup lists); identical items are only counted. Changing the "for all" choice resets the rows; Merge sends only rows that differ from it. Format/encoding can be corrected in the dialog (reads the files again). At 390 px the rows stack and nothing scrolls sideways
- [ ] After a merge: a notice with Undo summarizes it (identical items collapsed into one line, warnings for skipped/replaced items first); toolbar Undo (and Ctrl+Z) reverts the whole merge in one step; new channels are shown on the Channels tab; "No conflicts" and "all identical" merges work; Cancel leaves the working copy unchanged
- [ ] Sources: the Load tab and the Config tab list the original load and every merge (name, format, counts, time); reload and Restore show them again. (Undo of a merge does not remove its entry.)
- [ ] Autosave: after an edit the toolbar says "Saved in this browser at ..."; reload offers "Restore your unsaved work"; Restore reopens it with its undo state empty; Discard (and Settings > Discard saved working copy) removes it
- [ ] A private window (or blocked site data): the toolbar says automatic saving is unavailable, and closing the tab with unsaved changes asks first
- [ ] Cancel during a long import with a working copy open: the last automatic copy is restored and the page says so

Export
- [ ] Save as plungle JSON downloads `<source>.json`; "No unsaved changes" appears; the file loads again
- [ ] Target list has every driver that can generate plus plungle JSON; import instructions show
- [ ] Export shows the conversion report; Download saves `<source>-<target>.zip` (multi-file) or the single file
- [ ] A result with errors shows the confirmation checkbox, and Download stays disabled until it is checked
- [ ] An edit after exporting hides the old report
- [ ] The zip contains the driver files and `README.txt`; the target CPS accepts the files

Settings
- [ ] Header Settings opens by pointer or keyboard; Escape closes it and returns focus; clicking or tabbing away closes it
- [ ] Dark/Light and Compact/Comfy change every view and dialog, survive reload, and still work when storage is blocked
- [ ] With a scrolled grid and selected rows, density changes preserve the viewport row and selection; edit, drag, and undo still work
- [ ] More actions remain reachable by keyboard and fit at phone width; closing a dialog returns to a visible control
- [ ] Upload a valid bandplan: name changes, the open codeplug is re-validated (Problems tab); reload the page and it is remembered
- [ ] Upload an invalid bandplan (garbage JSON): errors shown, previous bandplan kept
- [ ] Reset to default; Download default bandplan saves JSON

Robustness and accessibility
- [ ] Drop a binary file (e.g. a PNG): diagnostics, no crash
- [ ] Tab through the whole page with the keyboard: focus is always visible, every control works, the grid moves with the arrow keys
- [ ] Screen reader announces status messages (Reading..., Read N channels, Converted...) and edit notices
- [ ] 375 px wide (browser responsive mode): no horizontal page scroll
- [ ] Explicit light and dark themes both look right, regardless of the system theme; touch controls stay large in both density modes
- [ ] Works offline after one load (disconnect, reload)
- [ ] Network tab shows no requests carrying file contents, and no third-party requests
