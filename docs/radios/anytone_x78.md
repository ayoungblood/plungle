# docs/radios/anytone_x78

`anytone_x78` reads and writes the CSV export of the **Anytone CPS** (customer programming software) for the AT-D878UV. It also reads the export of the D578UV CPS, a slightly newer layout of the same format (layout supported, **power levels unverified**: a D578UV is a mobile and transmits much more at each level than the D878UV wattages used here; every output in that layout carries a warning). The AT-D878UV II, AT-D868UV and AT-D168UV use the same CPS family and probably work, but are untested. The Alinco DJ-MD5T CPS is almost the same format; its driver is deprioritized (BACKLOG.md), and the code is structured (`drivers/anytone/`, a `Dialect` struct of constants) so that a second dialect can be added cheaply.

Evidence levels used on this page: **fixture** (`fixtures/anytone_d878uv/`, real exports), **legacy** (`legacy/src/radios/anytone_x78.rs`), **web/manual** (listed under "Sources"), **inferred** (reasoned from the above, not seen in a file) and `??` (unknown). Nothing on this page has yet been verified by importing a plungle-generated package into the CPS or on a radio.

Versions: `basic/` was exported by the Anytone D878UV CPS 3.04 (CONTINUITY.md; its `.rdt` is `basic.rdt`). `rmham_anytone_2024-11-27/Export/` (RMHAM sample codeplug, 2024-11-27) was exported by the **D578UV** CPS (its `.LST` is named `..._578_...`, and the layout differs as described below); the same folder has `.rdt` files for the 168, 578, 868 and 878.

## What it supports

* Analog FM and DMR channels. Mixed `A+D` channels are read as their transmit mode (see "Mixed-mode channels").
* Channels: name, RX/TX frequency, bandwidth (12.5 / 25 kHz), CTCSS and DCS tones (including custom CTCSS), power (Low / Mid / High / Turbo), receive-only (`PTT Prohibit`), TX permit / busy lock, DMR color code, timeslot, contact, receive group list, radio ID, scan list.
* Zones (up to 250 channels), scan lists (up to 50 channels), DMR contacts (group, private, all call, alert), receive group lists, radio IDs.

Not converted, but **kept** when the same driver writes the codeplug back (the shared JSON carries them as driver extras; other radios ignore them): every other column of `Channel.CSV` (encryption, APRS, 2-tone/5-tone, DTMF IDs, ...), scan list timing and priority channels, a zone's A/B channels, `Zone Hide`, the VFO A/B rows, and the files `APRS`, `HotKey_*`, `OptionalSetting`, `AlertTone`, `FM`, `DTMFEncode`, `2/5ToneEncode`, `AnalogAddressBook`, `DigitalContactList`, `PrefabricatedSMS`, `Roaming*`, `GPSRoaming`, `AMAir`, `AESEncryptionCode`, `ARC4EncryptionCode`, `AutoRepeaterOffsetFrequencys`.

## Exporting from the Anytone CPS

1. Open the codeplug (`.rdt`) in the Anytone CPS.
2. Choose **Tool > Export > Export All (Default CSV FileName)** (menu path from the legacy Alinco notes, unverified for the D878UV CPS 3.04) and pick an **empty folder**.
3. The CPS writes about two dozen `.CSV` files and one `.LST` file (named after the codeplug). Give plungle the folder (or a zip of it). Only `Channel.CSV` is required; `Zone.CSV`, `ScanList.CSV`, `TalkGroups.CSV` (or `ContactTalkGroups.CSV`), `ReceiveGroupCallList.CSV` and `RadioIDList.CSV` are converted, the rest are passed through for Anytone output.

## Importing into the Anytone CPS

1. Put the generated files in one folder; keep their names. plungle always writes the `.LST` file, which lists the CSV files.
2. Close any program that has them open (a spreadsheet locks them).
3. In the CPS choose **Tool > Import** and select the `.LST` file (menu wording and the use of the `.LST` are **unverified**; the CPS writes the index on export, and the legacy driver wrote no `.LST`; how its output was imported is not documented).
4. Check the result, save under a new name, and only then write it to the radio.

When the codeplug comes from another format, plungle writes only the six files it converts (and the `.LST`); the other tables (hotkeys, APRS, ...) are not in the package, so the CPS keeps its own. Whether the CPS accepts a partial package is `??` (see the checklist).

## Limitations

* Only FM and DMR channels. AM channels are left out with an error (`C0004`).
* No per-channel transmit timeout, squelch level or scan skip flags: the radio has one global timer and squelch (`OptionalSetting.CSV`). These are reported as information (`C0006`).
* A channel has at most one custom CTCSS tone, shared by receive and transmit; tones outside 62.5-254.1 Hz and custom 50-260 Hz are dropped with a warning.
* No DMR ID is invented: converting from a format without radio IDs leaves the `Radio ID` cell empty and says so (`C0007`).
* TX is possible on whatever the radio allows; the CPS does not check licenses. plungle validates against the bandplan.

---

# Driver specification

## Files

The fixtures' exports have 24-26 files. plungle reads the files below; every other `.csv` file in the same folder is kept verbatim (decoded text, LF line ends) in the codeplug's extras under its file name.

| File | Fixture rows | Content | plungle |
| --- | --- | --- | --- |
| `Channel.CSV` | 21 (basic), 257 (rmham) | channels, plus VFO A/B as numbers 4001 and 4002 | channels |
| `RadioIDList.CSV` | 2 / 1 | the radio's DMR IDs with names | radio IDs |
| `Zone.CSV` | 3 / 18 | zones | zones |
| `ScanList.CSV` | 3 / 9 | scan lists | scan lists |
| `TalkGroups.CSV` (878) or `ContactTalkGroups.CSV` (578) | 10 / 31 | digital contacts | talkgroups |
| `ReceiveGroupCallList.CSV` | 2 / 18 | receive group lists | talkgroup lists |
| `*.LST` | | index: count, then `index,"file name"` per file | name kept; regenerated |
| all other `*.CSV` | | see above | kept verbatim |

The package folder is the one holding `Channel.CSV`; files elsewhere are reported as unused (`F0003`, info), and so are `.rdt`/`.dcf` CPS codeplug files (`.rdt` files are read by the [anytone_rdt](anytone_rdt.md) drivers, not this one). Missing files: `Channel.CSV` is fatal (`F0002`); `TalkGroups` and `Zone` are warnings; the rest are information.

The `.LST` file (fixture: `basic.LST`) is the CPS's index of the export: the number of files on the first line, then one line per file, `0,"Channel.CSV"`. plungle writes one listing exactly the files it wrote, in the CPS's order (878 and 578 order agree: Channel, RadioIDList, Zone, ScanList, AnalogAddressBook, TalkGroups, PrefabricatedSMS, FM, ReceiveGroupCallList, 5ToneEncode, 2ToneEncode, DTMFEncode, HotKey_*, DigitalContactList, AutoRepeaterOffsetFrequencys, RoamingChannel, RoamingZone, APRS, AMAir, GPSRoaming, OptionalSetting, AlertTone, AESEncryptionCode, ARC4EncryptionCode). Its name is kept when read, else `plungle.LST`. Whether the CPS needs the `.LST` to import is `??`.

### Channel.CSV

Header (878 layout, 55 columns, all names quoted; fixture `basic`):

```
"No.","Channel Name","Receive Frequency","Transmit Frequency","Channel Type","Transmit Power","Band Width","CTCSS/DCS Decode","CTCSS/DCS Encode","Contact","Contact Call Type","Contact TG/DMR ID","Radio ID","Busy Lock/TX Permit","Squelch Mode","Optional Signal","DTMF ID","2Tone ID","5Tone ID","PTT ID","Color Code","Slot","Scan List","Receive Group List","PTT Prohibit","Reverse","Simplex TDMA","Slot Suit","AES Digital Encryption","Digital Encryption","Call Confirmation","Talk Around(Simplex)","Work Alone","Custom CTCSS","2TONE Decode","Ranging","Through Mode","APRS RX","Analog APRS PTT Mode","Digital APRS PTT Mode","APRS Report Type","Digital APRS Report Channel","Correct Frequency[Hz]","SMS Confirmation","Exclude channel from roaming","DMR MODE","DataACK Disable","R5toneBot","R5ToneEot","Auto Scan","Ana Aprs Mute","Send Talker Alias","AnaAprsTxPath","ARC4","ex_emg_kind"
```

The D578UV CPS (fixture `rmham`) renames `Simplex TDMA`, `Slot Suit`, `Through Mode` and `Exclude channel from roaming` to `TDMA`, `TDMA Adaptive`, `Simplex` and `Exclude Channel From Roaming`, and drops `Ana Aprs Mute` and `AnaAprsTxPath` (53 columns). Defaults also differ there (analog `Color Code` 0, `Custom CTCSS` 0.0, analog `DMR MODE` 1); the driver recognizes this layout by the `TDMA Adaptive` column.

| Column | Format (fixture) | plungle mapping |
| --- | --- | --- |
| `No.` | channel slot 1-4000; VFO A/B are 4001 and 4002; gaps exist (basic: 10, 14, 21 unused) | order only; a number that is not the previous + 1 is kept as extra `No.`; rows above 4000 are kept verbatim as the VFO rows |
| `Channel Name` | text, 16 characters (fixture: channels, zones, scan lists and receive group lists up to 16) | name |
| `Receive Frequency`, `Transmit Frequency` | MHz, 5 decimals, no leading tab (`146.52000`) | frequencies (integer Hz); finer than 10 Hz is rounded and reported |
| `Channel Type` | `A-Analog`, `D-Digital`; `A+D TX A`, `D+A TX D` (inferred, not in a fixture) | mode; see "Mixed-mode channels" |
| `Transmit Power` | `Low`, `Mid`, `High`, `Turbo` (fixture: Low, Mid, High) | power: 1, 2.5, 5, 7 W (nominal, legacy) |
| `Band Width` | `12.5K`, `25K`; digital rows `12.5K` | FM bandwidth |
| `CTCSS/DCS Decode`, `CTCSS/DCS Encode` | `Off`, CTCSS with one decimal (`62.5`, `100.0`, `260.0`), DCS `D021N` / `D000I`; digital rows `Off` | RX / TX tone |
| `Contact`, `Contact Call Type`, `Contact TG/DMR ID` | name, `Group Call` / `Private Call` / `All Call`, ID of the TX contact. Analog rows carry the first contact (CPS behavior) | digital: talkgroup, found by name and ID; analog: kept as extras only if not the first contact |
| `Radio ID` | the *name* of an entry of `RadioIDList.CSV` (`ID12345678`) | digital: radio ID reference; analog: kept only if not the first ID |
| `Busy Lock/TX Permit` | analog `Off`, `Channel Free`, `Different CDT`; digital `Always`, `ChannelFree`, `Same Color Code`, `Different Color Code` | TX permit (see below) |
| `Squelch Mode` | `Carrier`, `CTCSS/DCS`; digital `Carrier` | derived from the RX tone |
| `Color Code`, `Slot` | 0-15, 1-2; analog rows 1 / 1 (578: 0 / 1) | DMR color code, timeslot |
| `Scan List` | scan list name or `None` | scan list reference |
| `Receive Group List` | list name or `None` | talkgroup list reference |
| `PTT Prohibit` | `On` / `Off` | receive only |
| `Custom CTCSS` | `251.1` (578: `0.0`); the value of the one custom tone | written when a tone is not in the CPS's list |
| all others | `Off`, `0`, `1`, `Normal Encryption`, ... | extras when not the CPS default |

Vocabularies are **fixture**-verified except where marked inferred. In the fixtures `Transmit Power` `Turbo` never appears (the channel named "VHF Turbo Cross" has `High`), so its 7 W is from legacy only. The Anytone CTCSS list is 62.5 Hz plus the standard tones up to 254.1 Hz (fixture: `62.5`, `254.1`); any other tone from 50 to 260 Hz is a custom tone, written both as the tone and in `Custom CTCSS` (fixture row `VHF CTCSS C260`).

### Other modeled files

| File | Columns | Notes |
| --- | --- | --- |
| `RadioIDList.CSV` | `No.`, `Radio ID`, `Name` | The 578 header has `"Name","Name"` but rows have three values; the header is kept and rows written as read. |
| `TalkGroups.CSV` | `No.`, `Radio ID`, `Name`, `Call Type`, `Call Alert` | `Call Alert` is `None` or `Online Alert` (fixture); other spellings (`Ring`, inferred) are kept as extras and count as alert. |
| `ReceiveGroupCallList.CSV` | `No.`, `Group Name`, `Contact`, `Contact TG/DMR ID` | pipe-separated names and IDs. |
| `Zone.CSV` | `No.`, `Zone Name`, `Zone Channel Member`, `... RX Frequency`, `... TX Frequency`, `A Channel` (+ RX/TX), `B Channel` (+ RX/TX), `Zone Hide ` | The header really has a trailing space in `Zone Hide `; the 578 header leaves the `B Channel` name blank (handled). A and B channels may be any channel, not only members; kept as extras (channel ids) unless they are the first two members. |
| `ScanList.CSV` | `No.`, `Scan List Name`, member lists, `Scan Mode`, `Priority Channel Select`, `Priority Channel 1/2` (+ frequencies), `Revert Channel`, `Look Back Time A/B[s]`, `Dropout Delay Time[s]`, `Dwell Time[s]` | Only name and members are modeled; the rest are extras when not the 878 default. |

Members of zones and scan lists are listed as names with their RX and TX frequencies in parallel `|`-separated columns. Names can repeat (different frequencies), so references are resolved by name **and** frequencies; a name whose frequencies do not match still resolves, with a warning. Contacts are likewise found by name and ID.

## Encoding and syntax

| Aspect | Value |
| --- | --- |
| Encoding | Pure ASCII in both fixtures, so the real encoding is unknown. plungle reads UTF-8 (or a BOM) and otherwise Windows-1252, and writes **Windows-1252** (assumption: a Windows program writing Western names). A Chinese-locale CPS would write GBK (`??`); use the encoding override. |
| BOM | None in the fixtures; stripped if present, never written. |
| Quoting | **Every field quoted**, including numbers and the header row (fixture), with `""` for a quote inside a field. Exceptions in the 578 export: the blank `B Channel` header cell is unquoted, and `AMAir.CSV` contains a NUL character inside a quoted name. Reading accepts unquoted fields. |
| Delimiter | Comma; a `;` file is sniffed and read (decimal comma accepted); output is always comma. |
| Line endings | The fixtures are LF because git normalized them (CONTINUITY.md), **except `AMAir.CSV`, which git left alone because of its NUL byte: it is CRLF** (fixture bytes). That is the one piece of evidence that the CPS writes CRLF, so plungle writes **CRLF** everywhere (constant `LINE_ENDING` in `anytone/mod.rs`) and tests compare with CR removed. Every file, including the last line, ends with a line ending. |
| Header row | Always present and spelled as above; kept byte for byte when it differs from the 878 header. |
| File names | Upper-case `.CSV` and `.LST`, matched ignoring case on read. |
| Numbers | Frequencies `MHz` with 5 decimals; CTCSS one decimal; IDs and counts plain integers. |

## Limits

| Limit | Value | Source |
| --- | --- | --- |
| Channels | 4000 (+ VFO A/B as 4001, 4002) | legacy; fixture numbering |
| Channel, zone, scan list, contact, receive group list, radio ID name | 16 characters | legacy; fixture (16-character names present) |
| Zones; channels per zone | 250; 250 | legacy docs |
| Scan lists; channels per list | 250 (guess); 50 | legacy writer truncates at 50 |
| Contacts | 10000 | legacy docs |
| Receive group lists; contacts per list | 250 (guess); 64 (guess) | memory of the D878UV spec, unverified; fixture max 9 members |
| Radio IDs | 250 (guess) | memory of the D878UV spec, unverified |
| Frequency ranges | 136-174 and 400-480 MHz (the CPS's own settings say 400-520), plus 220-225 MHz | spec / legacy docs; 220-225 added because the RMHAM sample has a 224.74 MHz channel (unverified for any radio) |
| Power | Low 1 W, Mid 2.5 W, High 5 W, Turbo 7 W (6 W on UHF) | legacy comments; the D578UV mobile levels are higher, so its channels are treated as these nominal values |
| Color code, timeslot | 0-15, 1-2 | DMR |
| Custom CTCSS | 50-260 Hz | legacy docs (`docs/radios.md`) |

## What the plungle driver does (decisions)

* **Rows**: a row without a name, with an unknown `Channel Type`, or with an unreadable or zero frequency is skipped (`P0005`); other bad values are replaced and reported (`P0004`): power default, tone none, bandwidth 25K, color code 1, timeslot 1. The Alinco spelling `TX Prohibit` is read as `PTT Prohibit`; a header with neither gets a warning (`P0002`, lowered from error) that receive-only channels cannot be told apart. Unreadable `PTT Prohibit` becomes **On** (receive only) and an unreadable `Busy Lock/TX Permit` becomes channel free, the safe readings.
* **Power**: names map to nominal watts; on write the highest level not exceeding the request is used, below 1 W is `Low` with a warning that it is more than requested; each change is `C0001`. A power the model leaves to the radio (`Default`, also an unreadable `Transmit Power`) is written as the **lowest level** (`Low`) so that it never becomes more than intended, with one warning (`C0001`) naming the channels. In the D578UV layout one extra warning (`C0001`) says the levels were chosen from D878UV wattages and the radio transmits more at each, so check power before use.
* **Mixed-mode channels** (`A+D TX A`, `D+A TX D`; inferred spellings): the model has no mixed mode, so the channel is read as its *transmit* mode with a warning (`P0008`), and the original type is kept as an extra, written back while the transmit mode is unchanged.
* **TX permit**: analog `Off` / `Channel Free` / `Different CDT` and digital `Always` / `ChannelFree` / `Same Color Code` / `Different Color Code` map to the model's permits. A permit the channel type has no setting for is written as channel free (never transmit over someone) and reported.
* **Squelch**: `Squelch Mode` is `CTCSS/DCS` exactly when there is an RX tone. A decode tone with `Carrier` squelch is not used by the radio, so it is not read as a tone (warning, kept as an extra).
* **Tones**: CTCSS in the CPS list are written as they are; others from 50-260 Hz as custom (`Custom CTCSS`); two different custom tones on one channel keep the TX tone and drop the RX tone (warning); outside 50-260 Hz the tone is dropped (warning).
* **Not written, information** (`C0006`): per-channel timeout, squelch level, scan skip flags. Contacts' alert is written (`Online Alert`).
* **Contacts**: a digital channel without a TX contact (for instance from OpenGD77, where only a TG list is set) gets the first contact of its receive group list, one warning per channel with before and after (`C0001`); with neither it is written empty. A contact called `None` is renamed (`None 2`), because a channel's `Contact` cell of `None` reads as no contact.
* **Radio IDs**: no ID is invented. Digital channels refer to the first radio ID unless the model says otherwise; a radio ID that is left out of the output (count limit) is replaced by the first one with a warning (`C0005`).
* **Kept headers**: a header kept from the CPS that lacks a column plungle computes (for instance `PTT Prohibit`, `Transmit Power`) gets that column appended and an information message (`C0007`), so no cell, least of all the receive-only flag, is silently dropped.
* **Channel numbers**: kept slot numbers are reused while they increase; if they would pass 4000 (colliding with the VFO rows) all channels are numbered 1, 2, 3, ... and that is reported (`C0007`, info).
* **Names**: control characters, a `|` (the CPS's list separator, replaced by `/`), empty names, characters outside Windows-1252 (`T0004`) and length (`C0002`) are fixed; scan lists, receive group lists and radio IDs (referenced by name alone) are made unique ignoring case and may not be called `None`; channels only need a unique name *together with* their frequencies (`C0003`). Zones and contacts are not made unique.
* **Counts**: the first N items are written, the rest named in one `C0004`; list members left out or over the list size in `C0005`.
* **VFO rows** (numbers above 4000) are not channels; they are kept verbatim for Anytone output and not synthesized for other sources (`??`: whether the CPS needs them).
* **Frequencies** finer than 10 Hz are rounded and reported; channels outside the ranges above or at 0 Hz are left out (`C0004`).

## Legacy driver vs plungle

Compared 2026-12-12 with `legacy/target/debug/plungle` (`parse` then `generate`) on both fixtures: the parsed channels (frequencies, power, TX permit, tones, contacts, lists, scan lists) and all counts agree. Intended differences:

* Legacy writes only six files and no `.LST`; plungle also writes every kept file and the index.
* Legacy drops VFO A/B; plungle keeps them (same-driver output).
* Legacy sets a zone's A/B channels to its first two members; plungle keeps the CPS's choice (basic fixture zone `VHF`).
* Legacy output for `basic` equals the fixture except those two points; for `rmham` it differs on most rows (878 headers and defaults, `Custom CTCSS` 251.1, scan list names derived from zones, `TalkGroups.CSV`). plungle reproduces both exports exactly.
* Legacy panics on unknown power, type or tone values; plungle reports diagnostics. Legacy has no frequency or count limits; plungle enforces its own.

## Manual CPS verification checklist

None of this has been done yet; record results in CONTINUITY.md.

1. Import the generated `.LST` of a plungle-converted codeplug (from OpenGD77) into the CPS; does it accept a package of only six files? Does it need the `.LST`? Does it need VFO rows 4001/4002?
2. Does the CPS accept `Transmit Power` `Turbo`, an empty `Radio ID`, an empty `Contact`, Windows-1252 names with accents, a custom CTCSS tone, mixed-mode types (`A+D TX A`)?
3. Check power with a meter: is `Turbo` 7 W and `High` 5 W on this radio?
4. Does the CPS write CRLF and which encoding does it write for non-ASCII names (export a channel named `Café` and `Привет`)?
5. Is the Alert spelling `Ring` real?

## Open questions

* Encoding and line endings of a fresh export (the evidence above is one file).
* Whether the real UHF limit is 480 or 520 MHz, and whether 220-225 MHz channels import.
* The mixed-mode, `Ring` alert and `Turbo` spellings.
* The list-size limits marked guess.

## Sources

* Fixtures: `fixtures/anytone_d878uv/basic/` (D878UV CPS 3.04), `fixtures/anytone_d878uv/rmham_anytone_2024-11-27/Export/` (D578UV CPS).
* Legacy: `legacy/src/radios/anytone_x78.rs`, `legacy/src/radios/alinco_djmd5t.rs`, `docs/radios.md`, `docs/radios/alinco_djmd5t.md`.
* qdmr's description of Anytone mixed-mode channels and call alerts (from memory, not re-checked).
