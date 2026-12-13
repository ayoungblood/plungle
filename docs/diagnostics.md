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

A frequency outside the target radio's range.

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

### I0001

**Internal error** (error)

A bug in plungle. Please report it.
