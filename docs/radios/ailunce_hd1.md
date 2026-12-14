# docs/radios/ailunce_hd1

`ailunce_hd1` reads and writes the CSV export of the **Ailunce HD1 CPS** (the HD1(GPS) CPS v3.03) for the Ailunce HD1 and HD1(GPS). The CPS exports only channels, the address book and priority contacts (talkgroups). Zones, scan lists, DMR IDs and talkgroup lists are not in the export, so a generated package has to be finished in the CPS after import.

Evidence levels used on this page: **fixture** (`fixtures/ailunce_hd1/basic/`, a real CPS export), **legacy** (the legacy driver's comments, `legacy/src/radios/ailunce_hd1.rs`), **(assumed)** (a value the driver uses without a source), and **(inferred)** (a reading of the fixture that the CPS has not confirmed). Nothing on this page has been verified by importing a plungle-generated package into the CPS or on a radio. See "Verified vs inferred".

Versions: fixture exported by the HD1(GPS) CPS v3.03. Other CPS versions and the non-GPS CPS are not checked.

## What it supports

* FM (analog) and DMR channels: frequencies, bandwidth (12.5 / 25 kHz), CTCSS and DCS tones, TX timeout, receive only, scan flag, power level, DMR color code, timeslot, talkgroup (contact) and RX group lists.
* Talkgroups from `PriorityContacts.csv`: All Call, Private Call and Group Call, with names and numbers.
* TX permission: receive only (Prohibit TX), channel free, and the DMR color code rule (see "Reading").

## Not converted

* **Zones, scan lists and radio IDs**: not in the export. Each channel's `ID Setting` (a name such as `radio-1`) is kept, but the DMR ID number behind it is not in the files. Set DMR IDs in the CPS.
* **Power wattage**: the CSV has only `Low`, `Mid` and `High`. The model gets the default power and the level is kept as an extra.
* **Alerts, squelch levels and AM channels**: not written (reported). The HD1 has no AM.
* **Columns without a model field** (VOX, GPS, encryption, kill and wake-up codes, and others): kept as extras, and only when they differ from the CPS default.

## Exporting from the Ailunce HD1 CPS

1. Open the codeplug in the Ailunce HD1 CPS.
2. Export the channels, contacts and priority contacts to CSV (the CPS's import/export menu; the exact wording is not recorded) into one **empty folder**.
3. Give plungle the folder, or the three files `Channels.csv`, `Contacts.csv` and `PriorityContacts.csv`. Do not rename them.

## Importing into the Ailunce HD1 CPS

1. Put the generated CSV files in one folder and keep their names.
2. Close any program that has them open (a spreadsheet locks them).
3. Import the channels, contacts and priority contacts from those files in the CPS.
4. Set your DMR IDs, create zones and scan lists, check the result, and save under a new name before writing to the radio.

## Reading an export

* **Channels.csv**: the rows `VFO-A` and `VFO-B` are not channels. They are kept verbatim and written back. Other rows with a name, a `Channel Type` (`Analog CH` or `Digital CH`) and valid frequencies are channels. A row without a name, a type or a valid frequency is skipped with a diagnostic (plungle never guesses a frequency). Other unreadable values become a safe value and are reported. Empty rows are ignored.
* **Talkgroup lists**: a digital channel's `Group Lists 1..33` cells name priority contacts. Channels with the same members share one list, named `Rx List 1`, `Rx List 2`, ... in file order. Writing flattens each channel's list back into its row.
* **References**: a `Contacts` cell reads `Priority Contacts: <alias>`, or `None`. Names are matched exactly. An unknown alias is dropped with a diagnostic. If two priority contacts share an alias, references use the first.
* **TX permission**: the first `Tx Authority` (`Allow TX`, `Channel Free`, `Prohibit TX`) sets receive only for `Prohibit TX` and channel free for `Channel Free`, on analog and DMR channels. The second `Tx Authority` (`Always`, `Color Code`, `Channel free`) applies to DMR channels: `Color Code` gives the same-color-code rule and `Channel free` gives channel free. If a DMR channel has both `Channel Free` and `Color Code`, plungle keeps the color code rule and warns. An unreadable first value is read as receive only, an unreadable second as channel free (the most restrictive reading).
* **Scan Add/Step**: `No` skips the channel in scan; `Yes`, or an unreadable value, scans it.
* **TOT**: `Endless` means no timeout. Any other `NNNS` is read as that many seconds (the reader does not check the 15-600 s range). An unreadable value becomes the CPS default (`75S` on write).
* **Power**: `High` is the default. `Low` and `Mid` are kept as an extra, and reported. An unreadable value is read as `High`.
* **Bandwidth**: `12.5K` or `25K`. An unreadable value becomes 12.5 kHz.
* **Tones**: `None`, a CTCSS frequency (`100.0`), or a DCS code (`D023N`). An unreadable tone becomes no tone, reported.
* **Color code and slot**: color code 0-15 and `Slot1` or `Slot2`. An unreadable color code becomes 1, reported.
* **Address book**: `Contacts.csv` has no model equivalent. Its rows are kept verbatim and written back by this driver only (reported as information). `PriorityContacts.csv` address columns (City, Province, Country) are kept when not empty.
* **Missing files**: no `PriorityContacts.csv` is a warning (channels cannot refer to talkgroups); no `Contacts.csv` is information. A channel file without `Channel Alias`, `Channel Type`, `Rx Frequency` or `Tx Frequency` cannot be read at all.
* **Detection**: a `Channels.csv` whose header has `Channel Alias` and `Tx Authority` is certain. `Channel Alias` alone is possible. A `Channels.csv` beside a `PriorityContacts.csv` is likely. OpenGD77's `Channels.csv` has `Channel Number` and `Colour Code` headers instead, so the two do not compete.

## Writing a package

* Always three files: `Channels.csv`, `Contacts.csv` and `PriorityContacts.csv`. Lines end in CRLF (assumed) with a trailing comma, as the CPS writes them, and the text is Windows-1252 without a BOM (assumed).
* **Channels.csv**: the two VFO rows (from the source codeplug, or the fixture's `VFO-A` 145.325 MHz and `VFO-B` 410.325 MHz, both digital, when the source is not an HD1 export; invented, unverified), then the channels numbered from 1, then empty rows up to 3000 rows in all. Channels beyond the first 3000 are left out and listed. AM channels are left out.
* **Frequencies**: MHz with 5 decimals. A frequency finer than 10 Hz is rounded and reported.
* **Power**: a level kept from an HD1 export is written back, otherwise `High`. An explicit wattage becomes the highest level that does not exceed it, using VHF 1/5/10 W or UHF 1/4/8 W (legacy notes, unverified). Below 1 W it is `Low`, reported as more than requested.
* **TOT**: `Endless` for no timeout (also 0). The default becomes `75S`. Other values round down to 15 s steps, never below 15 s or above 600 s; a change is reported.
* **Scan Add/Step**: `No` if the channel is skipped for scan (either flag), else `Yes`.
* **TX permission**: receive only gives `Prohibit TX`. Analog channel free gives `Channel Free` with `Always` in the second column. DMR: `Allow TX` with `Color Code` (same color code), `Channel free`, or `Always`. Different tone or color code has no equivalent and becomes channel free, reported.
* **Bandwidth**: 25K if 25 kHz or more, else 12.5K (reported when changed).
* **Tones**: `None`, a standard CTCSS tone or 62.5 Hz, or a DCS code as given (the CPS's DCS list is not documented). Other CTCSS tones become no tone, reported.
* **DMR channels**: color code, slot, `Contacts` as `Priority Contacts: <name>` (or `None`), and the first 33 members in `Group Lists N`. Analog channels get the CPS's usual contact cell (the All Call) unless the source had another.
* **PriorityContacts.csv**: name, call type, the address columns kept as extras, and the call ID (empty for All Call). Alerts are not written (reported).
* **Names**: commas, quotes and control characters become spaces. An empty name gets a numbered placeholder. Characters Windows-1252 cannot hold are replaced. Names are cut to 14 characters. Talkgroup names must be unique ignoring case and must not be `None` (a repeat gets ` 2`, ` 3`, ...), because channels refer to them by name. Channel names may repeat. Each change is reported.
* **Not written** (reported as information): zones, scan lists, radio IDs (DMR channels use the kept `ID Setting`, else `radio-1`), talkgroup lists not used by a DMR channel, alerts and squelch levels.

## Limits

| Item | Limit |
| --- | --- |
| Channels | 3000 (inferred from the fixture's padded rows; VFO rows not counted) |
| Channel and talkgroup names | 14 characters (assumed) |
| Talkgroups | no count limit declared |
| RX group list members per channel | 33 (the `Group Lists 1..33` columns) |
| Talkgroup lists | per channel, no count limit |
| Zones, scan lists, radio IDs | none in the export |
| Modes | FM and DMR; AM channels are left out |
| Frequency ranges | none declared (the fixture spans 145-462 MHz; the radio's coverage is not sourced) |
| TX timeout | 15-600 s in 15 s steps, or `Endless` (no timeout) |
| Power | `Low`, `Mid`, `High` (no wattage in the file) |
| CTCSS | 50 standard tones and 62.5 Hz (the list is assumed from the legacy notes and the fixture) |

## CPS quirks (from the fixture)

* `Channels.csv` has 69 columns and a trailing comma on every line. `Tx Authority` appears twice (the second is the DMR admit criterion). There are 33 `Group Lists N` columns and a `GPS Timing Report TX Contacts` column.
* The second `Tx Authority` spells `Channel free` with a lowercase f. The first spells `Channel Free`.
* Rows 1-2 are `VFO-A` and `VFO-B`. In `VFO-B` the `Scan Add/Step` cell holds `2.5K`, a bandwidth value. Plungle keeps these rows verbatim.
* Then the 20 channels (16 analog, 4 digital), then 2980 rows that contain only commas.
* Frequencies have 5 decimals (`145.32500`) and no leading tab.
* `Contacts.csv` has only its header row.
* All Call has an empty `Call ID`.
* The fixture's line endings are LF, but git normalized them (see CONTINUITY.md), so the CPS's real line endings are unknown.

## Verified vs inferred

**Read from the fixture** (a real CPS export; not a test of the CPS importing a plungle file):

* the three files, the column layout and trailing commas, the VFO rows, the 3000-row layout, the value spellings and the frequency format listed under "CPS quirks".

**Not verified** (assumed, inferred or from the legacy notes):

* CRLF line endings and Windows-1252 encoding (the fixture is LF and ASCII only).
* The 14-character name limit. The longest name in the fixture is 14 characters ("VHF RX Only---"); the legacy driver also used 14. Applied to talkgroup names as well, which is an assumption.
* Power wattages (legacy notes: VHF 1/5/10 W, UHF 1/4/8 W; not measured). The CPS only says `Low`, `Mid`, `High`.
* The CTCSS list (50 standard tones and 62.5 Hz) and DCS codes (written as read; the CPS's list is not documented).
* The meaning of the second `Tx Authority` as the DMR admit criterion, and the precedence of `Color Code` over `Channel Free` when both are set (the driver's choice).
* That `Endless` means no timeout.
* That the CPS accepts the default VFO rows, the empty address book, and packages without zones, scan lists or radio IDs.
* No frequency ranges are declared, because the radio's coverage is not sourced.
* The CPS's own import steps and menu names.

## Sources

* Fixture: `fixtures/ailunce_hd1/basic/` (HD1(GPS) CPS v3.03 export).
* Legacy driver (reference only): `legacy/src/radios/ailunce_hd1.rs`.
