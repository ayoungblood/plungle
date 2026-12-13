# Codeplug editor (plungle web)

The plungle web page lets you load a codeplug exported from a CPS, edit it in a spreadsheet-like editor, and export it for another radio. Everything happens in your browser. Your files are never uploaded.

> [!CAUTION]
> Check every result in your CPS before writing it to a radio, and only transmit where your license allows. Codeplugs configure transmitters: a wrong frequency, offset, tone, or power can break the law or interfere with others.

## 1. Page layout

* **Top area: Load and Export.** Load reads your files. Export saves or converts the working copy. Click the selected tab again to collapse the area.
* **Editor toolbar:** Undo and Redo, the **Check against** radio, the name of the open codeplug, the unsaved marker, and the autosave status.
* **Editor tabs:** Channels, Zones, Scan lists, Talkgroups, Talkgroup lists, Config, and Problems. Each tab label shows its item count and a badge for errors and warnings.
* **Settings** (bottom of the page): bandplan, and discarding the saved working copy.

## 2. Load a codeplug

1. In the Load tab, drop a folder, files, or a zip exported from your CPS onto the page, or use **Choose files**, **Choose folder**, or **Choose zip**. A plungle `.json` file also works.
2. Check **Format of these files**. plungle detects the format when it can; change it if the detection is wrong. Changing it re-reads the files.
3. If names show wrong characters, change **Text encoding**.
4. Read the export instructions shown for the format, and the **Problems found while reading** list if there is one.

To start from nothing, choose **New empty codeplug**.

Loading replaces the working copy. If you have unsaved changes, plungle asks first. Save your work (Export tab, **Save as plungle JSON**) if you want to keep it.

## 3. Edit items

Each tab is a table with one row per item. Fields that do not apply to a row (for example, color code on an FM channel) are blank and cannot be edited.

* **Edit in place:** select a cell and type, press **F2**, or double-click it. **Enter** saves and moves down, **Tab** saves and moves right, **Escape** cancels. If a value is not valid, the message appears under the cell and the editor stays open. Clicking elsewhere saves a value you changed; a choice list (such as Mode) changes nothing unless you pick a value.
* **Item form:** press **Shift+Enter** on a row, double-click its **#** cell, or use **Open** in the toolbar. The form shows every field of the item; on a narrow screen it opens full-screen. Previous and Next step through the items.
* **Add...** opens a form for a new item. **Duplicate** copies the selected items (Ctrl/Cmd+D). Tick **Also add copies to the same zones and scan lists** (channels) or **...talkgroup lists** (talkgroups) to put the copies in the same groups.
* **Delete** removes the selected items (or the focused row). The notice that follows lists everything removed, such as zone members, and offers **Undo**.
* Every change can be undone. See the shortcuts table below.

Changing a channel's **RX frequency** keeps its offset: the TX frequency moves by the same amount, and a simplex channel stays simplex. The notice reports the new TX frequency, and **Undo** restores both. To change the split, set **TX frequency** or **Offset** instead. plungle refuses an explicit power above 100 W, and an offset that would make the TX frequency zero or not valid.

Changing a channel's **Mode** converts it with defaults. Tones, talkgroups, or color codes that do not apply to the new mode are dropped, and driver-specific settings may be cleared. The notice lists each value dropped, with its old value, and **Undo** restores it.

## 4. Organize

* **Sort:** click a column header to sort by it (ascending, then descending, then off). A banner shows the sort and offers **Clear sort**. Sorting does not change the codeplug order. To keep the sorted order, click **Make this the channel order** (or the matching name for the tab). That is one undo step.
* **Move:** drag a row by its **#** cell, or select rows and press Alt+Up or Alt+Down. **Move** offers **To top**, **To bottom**, and **To position...**. Dragging and moving are off while a sort or filter is active.
* **Filter:** type in **Filter rows** (matches any cell, ignores case), or use the **FM**, **AM**, and **DMR** chips. **Showing X of Y** shows what is visible. Escape clears the text. Rows hidden by the filter are deselected, so Delete, Duplicate, and the other actions only affect the rows you can see.
* **Zones, scan lists, and talkgroup lists** have a member panel beside the table. Select one group to see its members. Use **Up**, **Down**, and **Remove** to order them, and **Add channels...** (or **Add talkgroups...**) to pick items with checkboxes. New members go to the end, in codeplug order.
* **Config** shows the radio IDs (edited like any table), the source files and their encodings, and driver-specific settings (read-only).
* **Add to zone...**, **Add to scan list...** (channels), and **Add to talkgroup list...** (talkgroups) add the selected items to an existing group, or to a new one you name.

## 5. Bulk edit

Select several rows (see the shortcuts) and choose **Edit selected...**. Only the fields you change are applied. Fields with different values show "(mixed)" until you change them. All the changes are applied as one edit, so one **Undo** takes back the whole bulk edit, and one notice lists everything that happened. Items a field does not apply to are skipped and reported.

To set the same value on the selection from the grid, type the value and press Ctrl/Cmd+Enter.

## 6. Check against a radio

Choose the radio in **Check against** (Editor toolbar). plungle then checks the codeplug against that radio's limits, such as how many channels it can hold, while you edit. Choose **None (no radio limits)** to remove those checks. The Problems tab lists everything found, and **Show** jumps to the item and field.

Band and frequency checks use the bandplan in Settings. Upload a different bandplan there if you need one.

## 7. Save and export

* **Save as plungle JSON** (Export tab) downloads your working copy. Load it again later to continue.
* **Export to:** choose the radio. plungle shows how to import the files into that CPS, then **Export** creates a conversion report.
* Read the report. If it lists errors, plungle asks you to tick a confirmation before **Download** is enabled.
* **Download** saves a single file, or a zip (`<source>-<target>.zip`) when the CPS needs several files. The zip also contains a `README.txt`.
* Editing after an export hides the old report. Export again before downloading.

## 8. Autosave

While you edit, plungle keeps the working copy in this browser's storage. It is never uploaded. The toolbar shows when it was last saved. When you come back to the page, **Restore your unsaved work** offers to reopen it. Restoring starts with an empty undo history.

To delete the saved copy, use **Discard saved working copy** in Settings. Restoring or discarding does not change your original files.

If the browser cannot store the working copy (for example, in a private window), the toolbar says so. Save to a file before closing the page. plungle asks before you close the page with unsaved changes.

## 9. Keyboard shortcuts

Shortcuts apply when a table cell is focused, unless noted.

| Keys | Action |
|---|---|
| Arrow keys | Move between cells |
| Home / End | First / last cell of the row |
| Ctrl/Cmd+Home / End | First cell / last cell of the table |
| PageUp / PageDown | Move one page |
| Type a character | Start editing with that character |
| Enter | Start editing (or save and move down while editing) |
| F2 or double-click | Start editing |
| Tab / Shift+Tab | Save and move right / left (while editing) |
| Escape | Cancel editing; clear the filter box |
| Ctrl/Cmd+Enter | Apply the value to all selected rows (while editing) |
| Space | Toggle a Yes/No field (on the checkbox column: select the row) |
| Shift+Space | Select or deselect the focused row |
| Shift+Enter | Open the item form |
| Shift+Arrow Up/Down | Extend the selection |
| Ctrl/Cmd+click | Add or remove one row from the selection |
| Shift+click | Select a range of rows |
| Ctrl/Cmd+A | Select all visible rows |
| Alt+Up / Alt+Down | Move the selected rows |
| Delete | Delete the selected rows (or the focused row) |
| Ctrl/Cmd+D | Duplicate the selected items |
| Ctrl+Z (Cmd+Z) | Undo |
| Ctrl+Shift+Z, Ctrl+Y (Cmd+Shift+Z) | Redo |
| Left / Right, Home / End (on the tab list) | Move between editor tabs |

Backspace does not delete rows. Undo and Redo do not work while you are typing in a field, so they do not change your text.

## 10. Value formats

What you type is checked when you press Enter or Apply. A value that cannot be read changes nothing.

| Field | Type | Examples | Notes |
|---|---|---|---|
| Frequency | MHz | `146.52`, `446.00625` | Optional `MHz` suffix. |
| Offset | MHz with sign | `+0.6`, `-5`, `0` | Sets the TX frequency from RX + offset. `0` is simplex. Refused if TX would be 0 or not valid. |
| Tone | CTCSS or DCS | `100.0`, `D023N`, `D023I` | Blank, `none`, or `off` means no tone. |
| Power | watts or mW | `default`, `5`, `0.5`, `500 mW` | Whole milliwatts; up to three decimals in watts. Above 100 W is refused. |
| Timeout | seconds | `default`, `off`, `180`, `180 s` | `off` disables the timeout. 0 is not allowed. |
| Squelch | percent | `default`, `50`, `50%` | 0 to 100. |
| Yes/No | flag | `yes`, `no`, `y`, `n`, `1`, `0` | Space toggles a field in the grid. |

## 11. Safety notes

* plungle changes a frequency, offset, tone, power, or transmit permission only as a result of an edit you make. Some edits have side effects: changing a channel's RX frequency also moves its TX frequency (the offset is kept), and changing its mode drops values that no longer apply. Every change and side effect is reported with its old and new values, and can be undone.
* While a file is loading, the editor is locked so no edit can reach the codeplug being replaced.
* Check the Problems tab before exporting. Errors mean the export may not work in the CPS, or may not do what you intended.
* Verify the codeplug in your CPS after import, and only transmit within your license privileges.
