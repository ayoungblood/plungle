# docs/radios/opengd77_rt3s

`opengd77_rt3s` reads and writes the CSV export of the **OpenGD77 CPS** (the customer programming software for the OpenGD77 open-source firmware) for the Retevis RT3S. Other OpenGD77 radios (Radioddity GD-77, GD-77S, DM-1801, RD-5R, Baofeng DM-1701 and others) use the same CPS and CSV format and will probably work, but are untested.

Evidence levels used on this page: **fixture** (`fixtures/opengd77_rt3s/basic/`, a real export), **legacy** (the legacy driver `legacy/src/radios/opengd77_rt3s.rs`), **web** (a URL, listed in "Sources"), and **(unverified)** (inference or a source we could not confirm). `??` means unknown. Nothing on this page has yet been verified by importing a plungle-generated package into the CPS or on a radio.

Versions: fixture exported by OpenGD77 CPS R2024.09.13.02, Retevis RT3S on OpenGD77 firmware 20240908 (from CONTINUITY.md).

## What it supports

* Analog FM and DMR channels (OpenGD77 has no other modes).
* Channel frequencies, bandwidth (12.5 / 25 kHz), CTCSS and DCS tones, squelch, power, TOT, receive-only, zone skip and all-channel skip, DMR color code, timeslot, contact and TG list.
* Contacts (talkgroup, private, all-call), TG lists (up to 32 contacts), zones (up to 80 channels).

Not converted (kept as driver extras where the same CPS re-imports them, ignored by other radios): per-channel DMR ID override, talker alias per timeslot, VOX, no-beep, no-eco, APRS config, location, contact timeslot override, DTMF contacts, APRS configurations. There are no scan lists in the OpenGD77 CSV.

## Exporting from the OpenGD77 CPS

1. Open the codeplug (`.g77`) in the OpenGD77 CPS.
2. Choose **File > CSV > Export to CSV** (menu wording from web sources, unverified for R2024.09.13.02) and pick an **empty folder**.
3. The CPS writes six files: `APRS.csv`, `Channels.csv`, `Contacts.csv`, `DTMF.csv`, `TG_Lists.csv`, `Zones.csv`. Give plungle the folder (or all six files).

## Importing into the OpenGD77 CPS

1. Put the generated files in one folder. The CPS asks for the **folder**, not a file, and looks for files with exactly these names (a file named `Channels (1).csv` is ignored; web: RepeaterBook).
2. Close any program that has the files open (a spreadsheet will lock them).
3. In the CPS choose **File > CSV > Import from CSV** and select the folder. This replaces the existing contacts, TG lists, channels, zones, and DTMF contacts in the open codeplug (web: G4EML guide, via search summary). **File > CSV > Append from CSV** adds channels to an existing codeplug instead and renumbers existing channels (web, unverified for contacts, TG lists, and zones).
4. Save the codeplug under a new name, inspect it, and only then write it to the radio.

Contacts, TG lists, channels, and zones refer to each other **by name**, so the files must be imported together and names must match exactly (web: G4EML guide). Do not edit the header rows (web).

## Limitations

* No scan lists, no DMR radio ID list, no general radio settings: the CSV export does not contain them.
* Only FM and DMR channels; AM and other modes cannot be written (diagnostic, channel skipped).
* TX is possible on the bands the radio and firmware allow; the CPS does not check the license. plungle validates against the bandplan.
* Names are limited to 15 characters (channels, zones, TG lists) and 16 (contacts), ASCII only (unverified for CSV; see Limits).
* Per-channel DMR ID override, talker alias, VOX, no-beep, no-eco, APRS, and location are preserved only when converting OpenGD77 to OpenGD77.
* "Power" levels are fixed steps (50 mW to 5 W) plus a user-defined level whose real wattage depends on the radio's settings.

---

# Driver specification

## File reference

The fixture package has exactly six files. All are present even when empty (`APRS.csv` and `DTMF.csv` contain only a header row). The plungle driver writes all six (legacy writes only the non-empty ones; whether the CPS accepts a missing file is ??). When reading, only `Channels.csv` is required: a missing `Contacts.csv`, `TG_Lists.csv` or `Zones.csv` is a warning (`F0002`, lowered from its usual error severity), a missing `APRS.csv` or `DTMF.csv` is information.

| File | Header columns | Rows in fixture | Content |
| --- | --- | --- | --- |
| `Channels.csv` | 28 | 18 | channels |
| `Contacts.csv` | 4 | 9 | DMR contacts (talkgroups, private, all-call) |
| `TG_Lists.csv` | 33 | 2 | receive groups: list name + up to 32 contact names |
| `Zones.csv` | 81 | 3 | zones: zone name + up to 80 channel names |
| `DTMF.csv` | 2 | 0 | DTMF contacts (header only in fixture) |
| `APRS.csv` | 14 | 0 | APRS configurations (header only in fixture) |

Fixture facts (verified by raw bytes): every data row has exactly as many fields as the header; there are no quote characters in any file; every file is pure ASCII.

### Channels.csv

Header row, exact (28 columns; note the inconsistent capitalization `Rx Frequency` / `RX Tone` and the odd `TS2_TA_Tx ID`):

```
Channel Number,Channel Name,Channel Type,Rx Frequency,Tx Frequency,Bandwidth (kHz),Colour Code,Timeslot,Contact,TG List,DMR ID,TS1_TA_Tx,TS2_TA_Tx ID,RX Tone,TX Tone,Squelch,Power,Rx Only,Zone Skip,All Skip,TOT,VOX,No Beep,No Eco,APRS,Latitude,Longitude,Use location
```

Example rows from the fixture (a leading TAB inside the frequency fields is literal, shown as `<TAB>`):

```
1,VHF Simplex,Analogue,<TAB>146.52000,<TAB>146.52000,25,,,,,,,,None,None,Disabled,Master,No,No,No,0,Off,No,No,None,0,0,No
4,A Tone D-D,Analogue,<TAB>147.39000,<TAB>147.99000,25,,,,,,,,D023N,D754I,Disabled,Master,No,No,No,60,Off,No,No,None,0,0,No
12,D Rep C1S1,Digital,<TAB>438.70000,<TAB>433.70000,,1,1,None,Brandmeister,None,Off,Off,,,,Master,No,No,No,120,Off,No,No,None,0,0,No
```

| # | Column | Meaning and format | Analog row | Digital row | Default | plungle mapping |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | `Channel Number` | 1-based position, increments by 1 without gaps (fixture 1..18; web: RepeaterBook "starts at 1, increments by 1"). | number | number | next number | Order in the list; the source number is provenance only. Renumber on write. |
| 2 | `Channel Name` | Free text. Fixture max 14 chars (`Squelch Closed`). Limit 15 (see Limits). | name | name | (required) | Channel name. Referenced by name from `Zones.csv`, so names must be unique and unchanged between files. |
| 3 | `Channel Type` | `Analogue` (British spelling) or `Digital`. | `Analogue` | `Digital` | (required) | Mode: `Analogue` = FM, `Digital` = DMR. Anything else: error for the row. |
| 4 | `Rx Frequency` | MHz, five decimals, **preceded by a TAB character**, unquoted: `<TAB>146.52000`. The CPS writes the tab itself (fixture; legacy comment says it stops Excel mangling the number). | yes | yes | (required) | RX frequency. Trim whitespace (including tab) before parsing; parse as integer Hz via decimal string, not `f64`. 5 decimals = 10 Hz resolution. Write the tab back. Whether the CPS import also accepts no tab is ?? (unverified). |
| 5 | `Tx Frequency` | same format. For receive-only channels it still holds a frequency (fixture ch 7: equal to RX). | yes | yes | (required) | TX frequency. |
| 6 | `Bandwidth (kHz)` | `25` or `12.5` (no trailing `.0`, no unit). | `25`, `12.5` | blank | `25` (unverified) | FM bandwidth: 25 = wide, 12.5 = narrow. Other value: warning, treat as 25 (unverified policy). |
| 7 | `Colour Code` | Integer 0-15. Fixture uses 0, 1, 15. | blank | `0`-`15` | `1` (web: RepeaterBook) | DMR color code. |
| 8 | `Timeslot` | `1` or `2`. | blank | `1`/`2` | `1` (unverified) | DMR timeslot. |
| 9 | `Contact` | Name of a contact in `Contacts.csv` (TX contact) or `None`. | blank | name or `None` | `None` | DMR TX contact reference (talkgroup, private, or all-call). Fixture: `None` when a TG list is set; a contact name when `TG List` is `None`. Both set at once is probably valid in the radio (firmware has independent TX-contact and group-list fields) but is not in the fixture (unverified); the legacy model allows both. |
| 10 | `TG List` | Name of a list in `TG_Lists.csv` (receive group list) or `None`. | blank | name or `None` | `None` | DMR receive group list reference. |
| 11 | `DMR ID` | DMR ID override for this channel; `None` = use the radio's ID. Only `None` appears in the fixture; format of an override is ?? (presumably decimal, unverified). | blank | `None` | `None` | No model field yet (BACKLOG: DMR ID per channel). Extra. Legacy writes `None` always. |
| 12 | `TS1_TA_Tx` | Talker alias transmitted on TS1. Fixture only `Off`. Other values reported for the CPS: `APRS`, `Text`, `APRS+Text` (web via search summary, unverified; firmware doc names them None/APRS/Text/Both). | blank | `Off` | `Off` | No model field. Extra. |
| 13 | `TS2_TA_Tx ID` | same for TS2 (note the header says `TS2_TA_Tx ID`). | blank | `Off` | `Off` | No model field. Extra. |
| 14 | `RX Tone` | `None`, a CTCSS frequency in Hz with **one decimal** (`67.0`, `254.1`, `100.0`, `88.5`, `162.2`, `77.0`), or a DCS code `D` + three octal digits + `N` or `I` (`D023N`, `D754I`, `D754N`, `D023I`). | tone or `None` | blank | `None` | RX CTCSS/DCS tone. DCS spelling: `D`, three digits, polarity `N` (normal) or `I` (inverted); no spaces. Write CTCSS as `{:.1}`. |
| 15 | `TX Tone` | same vocabulary. | tone or `None` | blank | `None` | TX CTCSS/DCS tone. RX and TX may differ and may be different kinds (fixture ch 5, 6). |
| 16 | `Squelch` | `Disabled`, `Open`, `Closed`, or `N%`. Fixture: `Disabled`, `Open`, `15%`, `Closed`, `5%`, `80%`. `Disabled` is not "no squelch": it means "use the radio's global squelch setting" (firmware doc: value 0 = global). | value | blank | `Disabled` | Squelch: `Disabled` = model Default; `Open` = 0%; `Closed` = 100%; `N%` = N percent in 5% steps. The firmware stores 4 bits (0 global, 1 open, 2-14 = 5% x (n-1), 15 closed, per the codeplug doc), which cannot reach the fixture's 80%; the real CPS mapping and highest accepted percentage are ??. |
| 17 | `Power` | `Master`, `P1`..`P9`, or `-W+`. | yes | yes | `Master` | Power. `Master` = model Default (the radio's global power setting). `P1`..`P9` = 50, 250, 500, 750 mW, 1, 2, 3, 4, 5 W. `-W+` = user-set power ("Max"): real wattage unknown, may be above 5 W or below 50 mW (legacy assumed 6 W). Fixture contains `Master`, `P1`, `P3`, `P5`, `P7`. |
| 18 | `Rx Only` | `Yes`/`No`. | yes | yes | `No` | Receive only (TX disabled). |
| 19 | `Zone Skip` | `Yes`/`No`. | yes | yes | `No` | Skip when scanning the current zone. |
| 20 | `All Skip` | `Yes`/`No`. | yes | yes | `No` | Skip when scanning all channels. |
| 21 | `TOT` | Transmit timeout in seconds, integer; `0` = no timeout. Fixture: 0, 60, 120. Legacy comment: 15-495 s in 15 s steps (unverified; the firmware stores it in 15 s units, per the legacy comment). | yes | yes | `0` | TOT: 0 = Infinite, else seconds. |
| 22 | `VOX` | Fixture only `Off`; other values ?? (presumably `On`, unverified). | `Off` | `Off` | `Off` | No model field. Extra. |
| 23 | `No Beep` | `Yes`/`No`. | `No` | `No` | `No` | No model field. Extra. |
| 24 | `No Eco` | `Yes`/`No`. Disable power saving on this channel. | `No` | `No` | `No` | No model field. Extra. |
| 25 | `APRS` | `None` or (presumably) the name of an APRS configuration from `APRS.csv`. Only `None` in the fixture. | `None` | `None` | `None` | No model field. Extra. |
| 26 | `Latitude` | Decimal degrees or `0` (fixture only `0`). | `0` | `0` | `0` | No model field. Extra. |
| 27 | `Longitude` | same. | `0` | `0` | `0` | No model field. Extra. |
| 28 | `Use location` | `Yes`/`No`. | `No` | `No` | `No` | No model field. Extra. |

Analog vs digital summary (fixture): analog rows leave columns 7-13 blank; digital rows leave 6 and 14-16 blank. `Contact`, `TG List`, `DMR ID` are `None` (not blank) on digital rows; `TS1_TA_Tx`/`TS2_TA_Tx ID` are `Off`. Columns 17-28 are filled on every row.

Older CPS versions had a different column set (web: a G4EML sheet says 24 columns; RepeaterBook's table has `Lat`/`Long` and `APRS` default `Yes`). The driver locates columns by header name (case-insensitive), not position. Required: `Channel Name`, `Channel Type`, `Rx Frequency`, `Tx Frequency` (missing: `P0002` error, no channels read). Every other column is optional: missing ones get the defaults above and are listed in one information diagnostic (`P0002` at info severity). Assumption (unverified): the 24-column version is the current one without the last four columns (`APRS`, `Latitude`, `Longitude`, `Use location`); the tests use that. Unknown columns give `P0003` (info) and their non-empty values are kept as extras and written after the standard columns. A row with more non-empty cells than the header is skipped (`P0001`).

### Contacts.csv

Header, exact:

```
Contact Name,ID,ID Type,TS Override
```

| Column | Meaning and format | Fixture examples | Default | plungle mapping |
| --- | --- | --- | --- | --- |
| `Contact Name` | Name referenced by `Channels.csv` (`Contact`) and `TG_Lists.csv`. Max 16 chars (fixture has `TGIF AsiaPacific`, exactly 16). Case-sensitive match (unverified). | `BM World`, `ALL CALL`, `Private1234` | (required) | Talkgroup/contact name. |
| `ID` | Decimal DMR ID. Fixture: 91, 310, 2, 16777215, 3108, 12345678, 110, 112, 28054. All-call is 16777215 (2^24 - 1). | `16777215` | (required) | Talkgroup ID. A valid DMR ID is 1..16777215; the firmware stores 8 BCD digits, so values up to 99999999 may be accepted (unverified). |
| `ID Type` | `Group`, `Private`, `AllCall`. Not `Group Call` etc. (the DMRhub web page shows `Group Call`/`Private Call` for an older contact-only import file with a different header). | `Group`, `Private`, `AllCall` | `Group` | Call type: Group, Private, AllCall. |
| `TS Override` | Forces the timeslot when calling this contact: `Disabled`, `1`, `2` (legacy comment; fixture only `Disabled`; firmware doc: None/TS1/TS2). | `Disabled` | `Disabled` | No model field. Extra. Legacy writes `Disabled` always. |

An "Alert" flag does not exist in this CSV (legacy sets `alert = false`).

### TG_Lists.csv

Header: `TG List Name,Contact1,Contact2,...,Contact32` (33 columns, exact spelling `Contact1`..`Contact32`, no space).

Row: list name, then contact names (each must exist in `Contacts.csv`), unused slots blank, always padded to 33 fields. Fixture:

```
Brandmeister,BM World,BM TAC 310,BM Colorado,,,,,,,,,,,,,,,,,,,,,,,,,,,,,
```

Mapping: TG list name and ordered references to talkgroups. Max 32 contacts per list (header). Name limit 15 (see Limits). A list referenced by `Channels.csv` `TG List`. Unknown contact names: legacy warns and drops the entry; the new driver should emit a diagnostic.

### Zones.csv

Header: `Zone Name,Channel1,Channel2,...,Channel80` (81 columns).

Row: zone name, then channel **names** in order, unused slots blank, padded to 81 fields. Fixture:

```
Simplex,VHF Simplex,UHF Simplex,,,,...
```

Mapping: zone name and ordered channel references (by name; first match if duplicated, as in legacy). Max 80 channels per zone (header). Name limit 15. The firmware also has an implicit all-channels zone that is not in the file (unverified). Fixture channels 16, 17, 18 are in no zone, so channels need not be in a zone. A channel may be in several zones (unverified).

### DTMF.csv

Header: `Contact Name,Code`. The fixture has no rows. Presumably one DTMF contact per row with a name and a digit string; max 32 entries of 16 digits (firmware doc; the same doc also says 64, conflicting). Row format ?? (unverified). No model field: pass through unchanged as an extra file when present, write the header-only file otherwise.

### APRS.csv

Header: `APRS config Name,SSID,Via1,Via1 SSID,Via2,Via2 SSID,Icon table,Icon,Comment text,Ambiguity,Use position,Latitude,Longitude,Baud rate setting`. The fixture has no rows. Per the firmware codeplug doc: up to 8 configurations, name max 8 chars, comment max 23, icon table Primary/Alternate, position ambiguity None/0.0005..0.5 degrees, baud 1200 or 300. Row spelling of values ?? (unverified). No model field: pass through as an extra file; write the header-only file otherwise. Channels reference these by name via `Channels.csv` `APRS` (unverified).

## Encoding and syntax

All verified from the fixture unless stated.

| Aspect | Value |
| --- | --- |
| Encoding | ASCII in the fixture (no byte above 0x7F in any file). Non-ASCII behavior ??. The firmware stores ASCII names (web: codeplug doc), so non-ASCII should be transliterated or replaced with a diagnostic. Web: a DMRhub page says OpenGD77 contact CSVs are UTF-8 (older, unverified). |
| BOM | None. Parsers must still strip a UTF-8 BOM defensively (a BOM would corrupt the first header name); whether the CPS tolerates a BOM on import is ?? |
| Line endings | **LF** in all six files, including the last line (every file ends with a single LF). No CR bytes anywhere, but git normalized the fixtures (CONTINUITY.md), so this is not proof of what the CPS writes. The legacy driver writes **CRLF**; whether the CPS import accepts either is ??. plungle writes **CRLF** (one constant, `LINE_ENDING` in `opengd77.rs`); tests compare with CR removed. |
| Delimiter | Comma in the fixture. Web (dzcb, DMRhub, unverified for this version): some OpenGD77 CPS versions use the Windows regional list separator (semicolon on e.g. German or Russian locales) both for export and import. A driver should sniff the delimiter from the header row (comma vs semicolon) on read and write comma. |
| Quoting | None: no field in the fixture contains a quote character, comma, or newline. A name containing a comma or quote would need RFC 4180 quoting; what the CPS does is ?? (unverified). Avoid by diagnosing such names. Fields with a leading TAB (frequencies) are not quoted. |
| Header row | Always present, spelled exactly as above, no trailing delimiter. |
| Trailing delimiters | None at the end of a line; empty cells are just consecutive commas. TG list and zone rows are padded with empty cells to the full column count (33 and 81). |
| Number formats | Frequencies `<TAB>` + MHz with 5 decimals; bandwidth `25` / `12.5`; CTCSS one decimal; TOT, color code, timeslot, IDs plain decimal integers; `Latitude`/`Longitude` `0`. |
| Empty-cell conventions | Blank = not applicable for the mode (analog-only columns on digital rows and vice versa). `None` = applicable but unset (tones, `Contact`, `TG List`, `DMR ID`, `APRS`). `Off` = talker alias and `VOX` unset. `Disabled` = squelch global, TS override unset. |
| File names | Exactly `APRS.csv`, `Channels.csv`, `Contacts.csv`, `DTMF.csv`, `TG_Lists.csv`, `Zones.csv` (case as shown; the CPS looks for these exact names in the chosen folder). |
| Row order | Channels by `Channel Number`; contacts in contact order; zone and TG list order as listed. |

## Limits

| Limit | Value | Source |
| --- | --- | --- |
| Channels | 1024 | web: RepeaterBook ("radio holds 1024 channels"); firmware codeplug doc (8 banks of 128); legacy |
| Channel name | 15 characters | web: RepeaterBook, firmware codeplug doc (ASCII, 15 bytes). Legacy used 16 and the fixture's longest is 14, so 16 is unproven; use 15 (unverified for the CSV import) |
| Zones | 68 | web: firmware codeplug doc; legacy |
| Zone name | 15 characters | web: firmware codeplug doc (legacy: 16) |
| Channels per zone | 80 | fixture header (`Channel1`..`Channel80`); web: firmware doc |
| Contacts | 1024 | web: firmware codeplug doc (legacy docs said 1024) |
| Contact name | 16 characters | fixture (`TGIF AsiaPacific` is 16); web: firmware doc |
| TG lists | 76 | web: firmware doc structure definition (the same doc also says 64 in prose; legacy docs said 76) |
| TG list name | 15 characters | web: firmware doc |
| Contacts per TG list | 32 | fixture header (`Contact1`..`Contact32`); web: firmware doc |
| DTMF contacts | 32 entries, 16 digits each (doc also says 64) | web: firmware doc (unverified) |
| DTMF contact name | 16 characters | web: firmware doc |
| APRS configurations | 8; name 8 chars, comment 23 | web: firmware doc |
| Scan lists | none in the CSV | fixture |
| TX frequency range | 144-148 MHz and 420-450 MHz on the RT3S; OpenGD77 supports only the 2 m and 70 cm amateur bands (RepeaterBook filters others out) | legacy docs/radios.md; web: RepeaterBook; actual radio range depends on model and firmware (unverified) |
| Power levels | `Master`, 50, 250, 500, 750 mW, 1, 2, 3, 4, 5 W, `-W+` | fixture (subset), legacy, web: firmware doc |
| TOT | `0` or 15-495 s in 15 s steps | legacy comment (unverified) |
| Color code | 0-15 | fixture/DMR spec |
| Timeslot | 1, 2 | fixture |
| DMR ID | 1..16777215 | DMR spec (contact IDs may be up to 8 BCD digits in the firmware, unverified) |

## Mapping rules for the driver

* Power, parse: `P1`..`P9` to 50, 250, 500, 750, 1000, 2000, 3000, 4000, 5000 mW; `Master` to Default; `-W+` has no known wattage (keep the original token as an extra and report an info diagnostic; legacy assumed 6 W). Write: choose the highest level not exceeding the requested power; if the request is below 50 mW use `P1` and report (legacy rounds up to `P1` silently, and treats anything of 6 W and above as `-W+`, which may transmit above the request). Report every change as a diagnostic.
* Tones: CTCSS parse `\d+(\.\d)?` Hz; DCS `D[0-7]{3}[NI]`; anything else: warning, treat as no tone (legacy panics). `Off` is accepted as `None` by legacy.
* Squelch: see column 16. Legacy writes percentages below 5 as `Open`, exactly 100 as `Closed`, otherwise rounds down to a multiple of 5 (`97` becomes `95%`).
* Bandwidth, tones, squelch exist only on analog rows; color code, timeslot, contact, TG list only on digital rows. Write the blank/`None`/`Off` conventions exactly as in the "Analog vs digital" note.
* References by name: write unique names (after truncation to the limits) and write the same strings in `Channels.csv`, `Zones.csv`, `Contacts.csv`, and `TG_Lists.csv`.
* Extras (driver-namespaced, round-trip same driver only): per channel `DMR ID`, `TS1_TA_Tx`, `TS2_TA_Tx ID`, `VOX`, `No Beep`, `No Eco`, `APRS`, `Latitude`, `Longitude`, `Use location`, plus the `-W+` token; per contact `TS Override`; whole-file extras `DTMF.csv` and `APRS.csv` rows. When writing from another driver use the defaults in the column tables.

## What the plungle driver does (decisions)

* **Rows**: a row without a name, with an unknown `Channel Type`, or with an unreadable or zero frequency is skipped (`P0005`, with line and column); plungle never guesses a frequency. Any other bad value is replaced by a default and reported (`P0004`, with file, line, column, the bad value and the replacement): power `Master`, tone none, squelch `Disabled`, bandwidth 25 kHz, color code 1, timeslot 1, TOT default, skip flags `No`. An unreadable `Rx Only` becomes **Yes** (receive only) as the safe reading.
* **Power**: `Master` is the model's default power. `-W+` is also read as default power, reported (`P0008`) and kept as extra `Power = -W+` so OpenGD77 output writes `-W+` again. On write the highest level that does **not exceed** the requested power is used (7 W gives `P9` 5 W, 1.5 W gives `P5` 1 W); below 50 mW gives `P1` with a warning that it is more than requested; every change is `C0001` with before and after.
* **Squelch**: `Disabled` is the default, `Open` is 0%, `Closed` is 100%. On write other values are rounded to the nearest 5% within 5-95% and reported.
* **TOT**: `0` is no timeout. A default timeout is written as `0` and reported once per codeplug (`C0007`, info). Other values are rounded down to a multiple of 15 s, but never below 15 s (0 would mean no timeout) and never above 495 s; each change is reported (`C0001`).
* **Bandwidth**: values other than 12.5 and 25 kHz are written as the next narrower one and reported. Tones are written as they are (CTCSS 50-300 Hz, any DCS code); whether the CPS rejects non-standard tones is ??.
* **Frequencies** finer than 10 Hz are rounded to 10 Hz and reported (`C0001`, a warning). Channels whose RX or TX frequency is 0 or outside 127-178 MHz / 380-564 MHz are left out (`C0004`); these ranges are declared in the driver's limits and are deliberately wide and **unverified** (MD-UV380-class hardware; the real range depends on radio and firmware). A receive-only channel with an unusable TX frequency gets its RX frequency there instead (reported). TX permit has no column: anything other than "always" is reported as changed (field `tx_permit`).
* **Names** (channels, contacts, TG lists) are made unique ignoring case; a contact or TG list may not be called `None` (that cell value means "no reference"), so it becomes `None 2` (`C0003`); a file that has such a name is reported when read (`P0009`), then references are written by the new name. Order of fixes: control characters, empty name, characters outside Windows-1252 (`T0004`), cut to the limit (`C0002`), unique by adding " 2", " 3", ... (`C0003`). Zone names are only cut.
* **Counts and lists**: the first N items in order are written; the rest are named in one `C0004` error, and list members that were left out or exceed the list size are named in `C0005` warnings. AM channels are left out (`C0004`).
* **Not written, information only** (`C0006`): scan lists, radio IDs, per-channel radio IDs, talkgroup alert.
* **Extras** (`extras["opengd77_rt3s"]` on the item): the unmodeled channel columns, the contact `TS Override`, unknown columns. They are stored only when they differ from the value the CPS writes by default for that row type, so a normal export has none. `APRS.csv` and `DTMF.csv` data rows are kept in the codeplug's extras under the file name (comma-separated rows) and written back unchanged; if their header is not the expected one the rows are dropped with `P0008`.
* **Folders**: all files are read from the folder that holds `Channels.csv`. If several folders have one, the shortest path is used and a warning (`F0007`) names them all; CSV files elsewhere are listed as unused (`F0003`, info).
* **Quotes**: every record is one physical line; the CPS writes no quotes, so a quoted field is only unquoted when it is well formed (`"a, b"`). Any other quote (`"Net" VHF`, an unclosed `"Home`) is kept as text and cannot swallow later lines. Written names that contain a comma or quote are quoted (RFC 4180); what the CPS does with them is ??.
* **Messages** quote at most 60 characters of file content.
* **Encoding**: input is UTF-8 or, if that fails, Windows-1252; output is always Windows-1252 without BOM. Delimiter `,` or `;` is sniffed on read (with `;`, a decimal comma is accepted); output always uses `,`.

## Legacy driver vs the fixture

Run 2026-12-12: `plungle parse -q opengd77_rt3s fixtures/opengd77_rt3s/basic/ x.json`, then `generate`, then compared with the fixture.

* `Channels.csv`, `Contacts.csv`, `TG_Lists.csv`, `Zones.csv`: byte-different only because legacy writes CRLF and the fixture is LF; `diff --strip-trailing-cr` shows no differences (size differences equal the line counts: 19, 10, 3, and 4 bytes). Header text, frequencies with the leading tab, tones, power, squelch, TG list and zone padding all match.
* `APRS.csv` and `DTMF.csv`: not generated by legacy (it ignores them on read, and skips empty files on write: it also omits `Contacts.csv`, `TG_Lists.csv`, and `Zones.csv` when those lists are empty).
* The fixture round-trips only because it uses defaults for everything legacy hard-codes on write: `DMR ID` `None`, `TS1_TA_Tx`/`TS2_TA_Tx ID` `Off`, `VOX` `Off`, `No Beep`/`No Eco` `No`, `APRS` `None`, lat/long `0`, `Use location` `No`, TS Override `Disabled`. Any real codeplug using these loses them.
* Legacy panics (`unwrap`/`panic!`) on an unrecognized power, tone, or squelch value, a missing column, or a non-numeric number; the new driver must return diagnostics instead.

## Open questions

* Whether the 24-column older format is really the current one minus the last four columns.
* Whether the CPS rejects non-standard CTCSS tones or DCS codes, and the real range of `Squelch` percentages.

* What the CPS emits for `-W+` power, DMR ID override, TA values other than `Off`, VOX other than `Off`, APRS config names, DTMF rows, and APRS rows: needs a fixture with those set.
* Whether the CPS accepts CRLF, a BOM, missing optional files, missing frequency tabs, or non-ASCII names on import.
* Real squelch percentage range and the exact channel-name limit in the CSV.
* Exact menu labels in R2024.09.13.02 (Export to CSV).

## Sources

* Fixture: `fixtures/opengd77_rt3s/basic/*.csv` (OpenGD77 CPS R2024.09.13.02).
* Legacy code: `legacy/src/radios/opengd77_rt3s.rs`, `legacy/src/structures.rs`, `docs/radios.md`.
* Web (secondhand: the G4EML PDF itself returned 404 and was known only via a search summary):
  * RepeaterBook wiki, OpenGD77 CSV import: https://www.repeaterbook.com/wiki/doku.php?id=radioddity_gd_77
  * G4EML "OpenGD77 CPS CSV Features" (search summary only): https://www.qsl.net/kc5djr/PDF%20Docs/OpenGD77_CPS_CSV%20Features.pdf
  * G4EML CSV utility guide overview: https://www.scribd.com/document/530301296/Instr-Ructions
  * OpenGD77 codeplug binary format (limits, name lengths, vocabularies): https://dmr-tools.github.io/codeplugs/opengd77_R20250119.html and https://dmr-tools.github.io/codeplugs/opengd77_R20260131.html
  * DMRhub contact import (older contact-only CSV, delimiter and encoding notes): https://dmrhub.ru/tech/en/import-kontaktov
  * dzcb GB3GF output note (semicolon delimiter): https://github.com/masenf/dzcb
