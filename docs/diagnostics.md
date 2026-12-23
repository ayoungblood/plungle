# Diagnostic codes

Every problem plungle reports has a stable code. The first letter is the category:

| Prefix | Category |
|---|---|
| F | Files and packages |
| T | Text encoding |
| P | Reading CPS files |
| S | plungle JSON (shared format) |
| B | Bandplan |
| V | Validation |
| C | Conversion |
| E | Editing (the codeplug editor) |
| Q | Selection (choosing items by criteria) |
| M | Merging codeplugs |
| I | Internal (a plungle bug) |

Severities: **error** (an item or the whole operation could not be completed), **warning** (completed, but the result differs from the input or is probably wrong), **info** (no action needed). The severity shown for each code below is its default; a driver may lower it where the problem matters less (for example, a missing optional file is reported as `F0002` with severity info).

This file is checked by a test: every code in `crates/plungle-core/src/diagnostics.rs` must have a section here.

### F0001

**No input files** (error)

The input contains no files.

### F0002

**Required file missing** (error)

A file the driver needs is not in the package.

### F0003

**File not used** (info)

A file in the package is not used by the driver.

### F0004

**Unreadable zip archive** (error)

A zip archive could not be read.

### F0005

**Unsafe path in zip skipped** (warning)

A zip entry was skipped because its path is unsafe (absolute or contains `..`).

### F0006

**Zip archive too large** (error)

The zip archive is too large to unpack safely.

### F0007

**Duplicate file name** (warning)

Two files in the package have the same name (ignoring case).

### F0008

**Could not write zip archive** (error)

A zip archive could not be written.

### T0001

**Text encoding detected** (info)

The encoding a file was read with (shown so the user can check it).

### T0002

**Invalid characters replaced while reading** (warning)

Bytes that are not valid in the encoding were replaced with U+FFFD.

### T0003

**File is not text** (error)

The file looks like binary data, not text.

### T0004

**Characters replaced while writing** (warning)

Characters the target encoding cannot represent were transliterated or replaced.

### T0005

**Unknown encoding name** (error)

An encoding name given by the user is not known.

### P0001

**Malformed CSV** (error)

The CSV structure is broken (unterminated quote, wrong field count, ...).

### P0002

**Required column missing** (error)

A column the driver needs is missing from the header row.

### P0003

**Unknown column** (info)

A column in the header is not known to the driver; its values are kept as extras.

### P0004

**Invalid value replaced with default** (warning)

A field value could not be understood; a default was used instead.

### P0005

**Record skipped** (error)

A whole record could not be read and was skipped.

### P0006

**Reference to unknown item** (warning)

A reference (to a channel, talkgroup, list, ...) names an item that doesn't exist.

### P0007

**Input does not match the selected format** (error)

The package does not look like the selected driver's format.

### P0008

**Unsupported feature ignored** (warning)

A feature in the input is not supported by plungle yet and was ignored.

### P0009

**Duplicate name** (warning)

Two items of the same kind have the same name; references to the name are ambiguous.

### S0001

**Invalid plungle JSON** (error)

The plungle JSON file could not be parsed.

### S0002

**Shared format version too new** (error)

The file was written by a newer plungle and cannot be read.

### S0003

**Shared format upgraded** (info)

The file was written by an older plungle and was upgraded on read.

### S0004

**Duplicate id** (error)

Two items of the same kind have the same id.

### S0005

**Id assigned** (info)

An id was generated or changed to make it unique.

### S0006

**Unknown field ignored** (error)

A field name in plungle JSON is not known (misspelled, or belongs to another mode); it was ignored. Fix the spelling (see `docs/format.md`); otherwise the value you meant to set has no effect.

### B0001

**Invalid bandplan** (error)

The bandplan file could not be parsed.

### B0002

**Invalid band range** (error)

A band's range is empty or inverted.

### B0003

**Overlapping bands** (warning)

Two bands overlap.

### B0004

**Bandplan in use** (info)

The bandplan in use (shown with validation results).

### B0005

**Bandplan version too new** (error)

The bandplan file was written by a newer plungle.

### V0001

**No channels** (error)

The codeplug has no channels.

### V0002

**Empty name** (error)

An item has an empty name.

### V0003

**Duplicate name** (warning)

Two items of the same kind have the same name.

### V0101

**Transmit frequency outside known bands** (warning)

The transmit frequency is not in any known band.

### V0102

**Receive frequency outside known bands** (info)

The receive frequency is not in any known band.

### V0103

**Crossband channel** (info)

Transmit and receive are in different bands.

### V0104

**Unusual repeater offset** (warning)

The repeater offset is not one of the band's usual offsets.

### V0105

**Transmit outside amateur bands** (warning)

The channel transmits outside amateur bands.

### V0201

**Empty list** (info)

A list (zone, scan list, talkgroup list) is empty.

### V0202

**Reference to missing item** (error)

A reference points to an item that does not exist.

### V0301

**Mode not supported by target** (error)

A mode the target radio does not support.

### V0302

**Frequency not supported by target** (error)

A frequency outside the target radio's range. The `radiofoundry` writer reports it as a warning for a frequency the Codeplug Editor cannot store (1 GHz or more); that channel is still written.

### V0303

**Too many items for target** (error)

More items than the target radio allows.

### V0304

**Name too long for target** (warning)

A name longer than the target radio allows.

### V0305

**List too long for target** (error)

A list with more members than the target radio allows.

### C0001

**Value changed for target** (warning)

A value was changed to fit the target (see the change field).

### C0002

**Name shortened** (warning)

A name was shortened to fit the target.

### C0003

**Name made unique** (warning)

A name was changed to make it unique on the target.

### C0004

**Item left out** (error)

An item was left out of the output.

### C0005

**Reference removed** (warning)

A reference was removed because its target was left out.

### C0006

**Data not written** (info)

Data the target format cannot store was not written.

### C0007

**Target default used** (info)

A value was set to the target's default because the source had none.

### E0001

**Value not accepted** (error)

A value typed into the editor could not be understood (for example a frequency that is not a number, a transmit frequency that would be zero or out of range, a power above 100 W, a tone that does not exist, or an empty name). Nothing was changed. The message says what was expected and gives an example.

### E0002

**Unknown item or field** (error)

An edit names an item id, field, or kind that does not exist, or a field that is calculated and cannot be edited (for example a channel's zones). Nothing was changed. This usually means the item was deleted or renamed since the list was shown.

### E0003

**Field does not apply** (warning)

A field does not apply to an item, so the item was skipped and left unchanged; the other selected items were edited. For example, color code only applies to DMR channels. Change the mode first, or select only the channels the field applies to.

### E0004

**References removed** (warning)

Deleting items also removed references to them: from zones, scan lists, and talkgroup lists, and from the scan list, talkgroup, receive group list, or radio ID of channels. The message names what was removed; Undo restores everything.

### E0005

**Settings dropped by mode change** (warning)

Changing a channel's mode dropped settings that only exist in the old mode (for example CTCSS tones when changing FM to DMR, or color code and talkgroup when changing DMR to FM). The message lists the old values; Undo restores them.

### E0006

**Driver-specific data cleared** (warning)

A channel's driver-specific data (columns of the CPS that plungle does not model) was cleared because its mode changed, since those columns often depend on the mode. The channel gets the target CPS's defaults for them when exported. Undo restores the data.

### E0007

**Already a member** (info)

Some items were not added to a list because the list already contains them (or they were given twice). A list contains each item at most once.

### E0008

**TX moved with RX** (warning)

Changing a channel's receive frequency also moved its transmit frequency, so the channel keeps its offset: a simplex channel stays simplex and a repeater channel keeps its repeater offset. The message shows the transmit frequency before and after. To transmit on a different frequency, set the transmit frequency or the offset afterwards. Undo restores both.

### E0009

**Item renamed** (info)

Find and replace changed the name of an item. The message and the change show the name before and after. Undo restores the old names.

### Q0001

**Unknown field in selection** (error)

A selection tests a field that the kind of item does not have, for example `"rx_tone"` on a zone. The help lists the field names of that kind (see [Selecting items](selection.md)). A selection with a problem selects nothing.

### Q0002

**Operator does not fit the field** (error)

The selection compares a field in a way its type does not allow, for example `less` on a name or `contains` on a yes/no field. The help lists the operators the field allows.

### Q0003

**Value missing or not understood** (error)

A test needs a value (`value`, and `value2` for `between`) and it is missing, or it cannot be understood for that field, for example `"abc"` as a frequency. Values are written as you would type them in the editor. `less`, `greater`, and `between` need a number, not "default" or "off".

### Q0004

**Unknown band in selection** (error)

The selection names a band that is not in the bandplan in use. Band names are compared ignoring case; the help lists the bands that exist.

### Q0005

**Criterion does not fit this kind of item** (error)

A test cannot apply to the kind of item being selected: a band test needs channels, "member of" needs channels (in zones or scan lists) or talkgroups (in talkgroup lists), and bands cannot be selected.

### Q0006

**Unknown zone or list in selection** (error)

A "member of" test names an id that no zone, scan list, or talkgroup list of that kind has. Leave out `id` to match membership in any of them.

### Q0007

**Invalid position range** (error)

A position range must start at 1 or higher and must not end before it starts.

### Q0008

**References removed by selection** (warning)

Keeping only the selected items left out some items that other items referred to (channels in zones and scan lists, talkgroups in talkgroup lists, a channel's talkgroup, scan list, or radio ID). The references were removed; the message names the item they were removed from.

### Q0009

**Items left out by selection** (info)

How many items of the selected kind were kept and how many left out.

### M0001

**Identical item merged** (info)

An item in the codeplug being merged has the same name and the same settings as an item already there, so it was merged into it: nothing was added, and anything that referred to the new copy refers to the existing item.

### M0002

**Incoming item skipped** (warning)

An item in the codeplug being merged has the same name as an existing item but different settings, and the conflict was resolved by keeping the existing one. The new item was skipped; anything that referred to it uses the existing item. The message shows both summaries and the first differences between the items (for example `TX tone: 100.0 here, 123.0 in the new one`; references are compared by the name of what they refer to).

### M0003

**Incoming item renamed** (info)

The conflict was resolved by keeping both: the new item was added with a unique name ("Name 2").

### M0004

**Existing item replaced** (warning)

The conflict was resolved by replacing the existing item with the new one. It keeps its place and id, so everything that referred to it now uses the new settings. The message shows what differed. Undo (in the editor) restores the old item.

### M0005

**Lists combined** (info)

A zone, scan list, or talkgroup list exists in both codeplugs; its members were combined: the existing members first, then the new ones that were not in it.

### M0006

**Cannot combine this kind of item** (warning)

"Combine" only works for zones, scan lists, and talkgroup lists. For any other kind of item the existing one was kept and the new one skipped.

### M0007

**Reference removed while merging** (warning)

An item in the codeplug being merged referred to an item that is not in that codeplug (a damaged or incomplete file). The reference was left out of the merged item.

### M0008

**Driver-specific settings not merged** (info)

The codeplug being merged has settings of its radio's CPS that plungle does not model (codeplug-level extras). Only the first codeplug's are kept; items keep their own driver-specific data.

### M0009

**Resolution for an unknown item ignored** (warning)

A conflict resolution was given for an id that the codeplug being merged does not have, so it was ignored.

### M0010

**Reference points to the existing item** (warning)

An item that was added from the codeplug being merged (or that replaced an existing one) used an item, such as a talkgroup or radio ID, that was skipped because an existing item has the same name but different settings (for example, talkgroup "Local" is 91 here and 92 in the new codeplug). It now uses the existing item, so its behavior may differ from what the other codeplug intended. The message and the before/after show both. To use the new item instead, merge again with "keep both" or "replace" for the skipped one. A channel or list that uses such an item is never treated as identical to an existing one, even if everything else matches; it is a conflict, and its differences name the item.

### I0001

**Internal error** (error)

A bug in plungle. Please report it.
