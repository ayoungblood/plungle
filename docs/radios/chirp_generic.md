# docs/radios/chirp_generic

`chirp_generic` reads and writes the CSV file that **CHIRP** (https://chirpmyradio.com, a free programmer for hundreds of mostly analog radios) imports and exports. CHIRP does the radio-specific work, so any radio CHIRP supports can be programmed through this one format, within what a CSV can hold: **analog FM and AM channels only**. There are no zones, scan lists, DMR channels, talkgroups, or radio IDs.

Evidence levels used on this page: **fixture** (`fixtures/chirp_generic/basic.csv`, a real CHIRP export), **source** (CHIRP's own Python source, `chirp/chirp_common.py` and `chirp/drivers/generic_csv.py` on https://github.com/kk7ds/chirp, read 2026-12-12 on the `master` branch, which is newer than the fixture's version), **legacy** (`legacy/src/radios/chirp_generic.rs`), **wiki** (https://chirpmyradio.com/projects/chirp/wiki/MemoryEditorColumns and https://chirpmyradio.com/projects/chirp/wiki/DevelopersToneModes), and **(unverified)** / `??` (inference or unknown). Nothing on this page has yet been verified by importing a plungle-generated file into CHIRP or onto a radio.

Version: fixture exported by CHIRP next-20241108 (from CONTINUITY.md).

## What it supports

* Analog channels: name, RX frequency, TX frequency (simplex, repeater offset, split, receive-only), FM / narrow FM / AM, CTCSS and DCS tones in every combination CHIRP has, power as a wattage, skip-when-scanning.
* The channel order and CHIRP's memory numbers (`Location`).

Not converted (kept as driver extras where CHIRP re-imports them, ignored by other radios): tuning step, comment, the D-STAR columns (`URCALL`, `RPT1CALL`, `RPT2CALL`, `DVCODE`), the priority flag of `Skip`, radio-specific power names such as `Low`, unused tone columns, unknown columns.

Reported when writing, never silently dropped: DMR channels (left out, error), zones, scan lists, talkgroups, radio IDs, squelch levels, transmit timeouts, zone-skip flags, TX permit.

## Exporting from CHIRP

1. Open your radio's image in CHIRP (or download it from the radio).
2. Choose **File > Export to CSV...** and save the file. (Menu wording from memory of CHIRP, unverified for next-20241108.)
3. Give plungle that `.csv` file. Any file name works; plungle recognizes the file by its header row (first column `Location`, with a `Frequency` column), like CHIRP itself.

## Importing into CHIRP

1. Open your radio's image in CHIRP (or download it from the radio).
2. Choose **File > Import from file...** and select the generated `.csv`.
3. In the import dialog select the channels and the memory locations to overwrite. CHIRP lets you choose where imported channels go, so the `Location` numbers rarely matter.
4. Check the channels in CHIRP, then upload to the radio. CHIRP applies the radio's own limits (name length, frequency range, tone and power choices) at this point and tells you what it could not import.

The generated file is named `chirp.csv`.

---

# Driver specification

## File

A single CSV file with a header row and one row per channel.

Header, exact (21 columns, from `Memory.CSV_FORMAT` in the source; the fixture matches):

```
Location,Name,Frequency,Duplex,Offset,Tone,rToneFreq,cToneFreq,DtcsCode,DtcsPolarity,RxDtcsCode,CrossMode,Mode,TStep,Skip,Power,Comment,URCALL,RPT1CALL,RPT2CALL,DVCODE
```

Example rows from the fixture:

```
1,10m Repeater,29.620000,-,0.100000,Tone,67.0,88.5,023,NN,023,Tone->Tone,FM,5.00,S,20W,,,,,
5,2m DCS,145.115000,-,0.600000,DTCS,88.5,88.5,071,NR,023,Tone->Tone,FM,5.00,,2.5W,,,,,
10,70cm Cross D>T,438.425000,+,5.000000,Cross,88.5,141.3,606,RN,023,DTCS->Tone,FM,5.00,,50W,,,,,
17,33cm RX 70cm TX,927.000000,split,433.700000,,88.5,88.5,023,NN,023,Tone->Tone,NFM,5.00,,1.0W,,,,,
```

When reading, plungle finds columns by header name (case-insensitive). Required: `Name`, `Frequency`; a missing one is `P0002` (error) and no channels are read. Every other column is optional (missing ones: one information diagnostic, CHIRP's defaults are used). Unknown columns: `P0003` (info); non-empty values are kept as extras and written after the standard columns. If a file has only one of `rToneFreq` / `cToneFreq`, it is used for both (CHIRP's loader does the same, source `_clean_tmode`).

Lines starting with `#` are comments in CHIRP files (source); plungle ignores them (they are not written back), also before the header (the delimiter is sniffed from the header, and message line numbers stay those of the file).

## Columns

| Column | Format (fixture / source) | plungle mapping |
| --- | --- | --- |
| `Location` | CHIRP memory number, integer. The fixture counts from 0 (real exports of a radio usually start at 1 and have gaps). | Position in the channel list. The number is kept as extra `Location` when it is not the row's position counted from 0, and used again on write. If kept numbers would clash (channels added or removed), all channels are numbered from 0 and an info diagnostic says so (`C0001` lowered to info). A bad number: `P0004`, position used. |
| `Name` | Free text, no limit in the format; the radio's limit applies when CHIRP imports. Not trimmed. | Channel name. May be empty or duplicated (nothing refers to a name). On write, control characters (line breaks) are replaced by spaces (`C0003`). No length limit is declared. |
| `Frequency` | MHz, exactly 6 decimals (`"%i.%06i"`, source `format_freq`). | RX frequency, parsed to the hertz. Missing, unreadable or zero: the row is skipped (`P0005`, error). |
| `Duplex` | `` (simplex), `+`, `-`, `split`, `off` (source: `Memory._valid_map`; CHIRP's own CSV reader only accepts blank, `+`, `-`). | See "Duplex and offset". |
| `Offset` | MHz, 6 decimals. Fixture default `0.600000` (CHIRP: 600 kHz). | See "Duplex and offset". |
| `Tone` | `` (none), `Tone`, `TSQL`, `DTCS`, `Cross`. CHIRP also has `TSQL-R` and `DTCS-R` (reverse tone squelch). | See "Tones". `TSQL-R`, `DTCS-R` and anything else: `P0004`, no tone. |
| `rToneFreq` | CTCSS Hz, one decimal. Default `88.5`. | The **transmit** tone when the mode uses it. |
| `cToneFreq` | CTCSS Hz, one decimal. Default `88.5`. | The **receive** tone (`TSQL`: also the transmit tone). |
| `DtcsCode` | Three digits, octal, zero-padded. Default `023`. | The transmit DCS code (`DTCS`: also the receive code). |
| `DtcsPolarity` | `NN`, `NR`, `RN`, `RR`: first letter transmit, second letter receive; `N` normal, `R` reversed. Default `NN`. | DCS polarity: `N` = normal (`D023N`), `R` = inverted (`D023I`). |
| `RxDtcsCode` | As `DtcsCode`. Default `023`. | The receive DCS code in cross modes. |
| `CrossMode` | `Tone->Tone`, `DTCS->`, `->DTCS`, `Tone->DTCS`, `DTCS->Tone`, `->Tone`, `DTCS->DTCS`, `Tone->` (source `CROSS_MODES`; the fixture has all but `Tone->`). Default `Tone->Tone`. | Used only when `Tone` is `Cross`. |
| `Mode` | `FM`, `NFM`, `AM` are converted. CHIRP has 23 modes (`WFM`, `NAM`, `DV`, `USB`, `LSB`, `CW`, ...; source `MODES`). | `FM` = 25 kHz, `NFM` = 12.5 kHz, `AM` = AM. A blank mode is read as FM (CHIRP's default). Any other mode: the row is skipped with a **warning** (`P0005` lowered from error), because the file is fine and the channel is just outside what plungle models. |
| `TStep` | kHz, 2 decimals, default `5.00`. | Extra, kept when not `5.00`. |
| `Skip` | `` (scan), `S` (skip), `P` (priority). | `S` = skip when scanning all channels. `P` is kept as extra `Skip`. Other values: `P0004`. |
| `Power` | A label: `50W` for 10 W and up, `5.0W` below (source `AutoNamedPowerLevel`); radios may have their own labels (`Low`, `High`, ...). CHIRP reads digits (watts) or `<number>W`. | See "Power". |
| `Comment`, `URCALL`, `RPT1CALL`, `RPT2CALL`, `DVCODE` | Blank by default (the last four are D-STAR). | Extras, kept when not blank. |

## Duplex and offset

| `Duplex` | TX frequency | Receive only |
| --- | --- | --- |
| `` | = RX | no |
| `+` | RX + Offset | no |
| `-` | RX - Offset | no |
| `split` | = Offset (the column holds the TX frequency) | no |
| `off` | = RX (kept, unused) | **yes**: TX is not permitted |

Rules:

* A row whose duplex is not one of these, or whose offset is needed but unreadable, would transmit on a guessed frequency, so it is skipped (`P0005`, error) with the line and column.
* A `-` offset larger than the RX frequency (negative TX), or a `split` TX frequency of 0, is skipped too.
* With simplex and `off` the `Offset` column is not a frequency; when it is not `0.600000` it is kept as extra `Offset`, so the round trip is exact.
* On write: receive-only gives `off`; TX = RX gives simplex; otherwise `+`/`-` with the difference as Offset, or `split` with the TX frequency as Offset when the two frequencies are more than 70 MHz apart. That is CHIRP's own rule (source `split_to_offset`; legacy used "more than 15% apart"). A `split` row whose frequencies are closer than 70 MHz is read normally and kept as extra `Duplex = split`, so it is written as `split` again.
* The TX frequency of a receive-only channel is not stored in CHIRP's file, so converting such a channel to CHIRP and back gives TX = RX. When the TX frequency differs from RX this is reported (`C0006`, info, with the lost frequency).

## Tones

Which tone columns matter depends on `Tone` and `CrossMode`. `rToneFreq` is always the **transmit** CTCSS tone, `cToneFreq` the **receive** CTCSS tone; `DtcsCode` is the transmit DCS code, `RxDtcsCode` the receive one (wiki; confirmed against the fixture and the legacy driver).

| `Tone` | `CrossMode` | Transmit tone | Receive tone |
| --- | --- | --- | --- |
| blank | (unused) | none | none |
| `Tone` | (unused) | CTCSS `rToneFreq` | none |
| `TSQL` | (unused) | CTCSS `cToneFreq` | the same `cToneFreq` |
| `DTCS` | (unused) | DCS `DtcsCode`, polarity letter 1 | DCS `DtcsCode`, polarity letter 2 |
| `Cross` | `Tone->Tone` | CTCSS `rToneFreq` | CTCSS `cToneFreq` |
| `Cross` | `Tone->DTCS` | CTCSS `rToneFreq` | DCS `RxDtcsCode`, polarity letter 2 |
| `Cross` | `DTCS->Tone` | DCS `DtcsCode`, letter 1 | CTCSS `cToneFreq` |
| `Cross` | `DTCS->DTCS` | DCS `DtcsCode`, letter 1 | DCS `RxDtcsCode`, letter 2 |
| `Cross` | `DTCS->` | DCS `DtcsCode`, letter 1 | none |
| `Cross` | `->DTCS` | none | DCS `RxDtcsCode`, letter 2 |
| `Cross` | `->Tone` | none | CTCSS `cToneFreq` |
| `Cross` | `Tone->` | CTCSS `rToneFreq` | none |

Every row of the fixture is one of these (all but `Tone->`) and was checked against the legacy driver. The tone columns that a row does not use still hold values in CHIRP's files (`88.5`, `023`, `NN`, `Tone->Tone`): plungle writes exactly those defaults, so a fixture round trip is byte-identical. If an import finds other values in unused columns (a radio driver may report what is stored in the radio), they are kept as extras (`rToneFreq`, `cToneFreq`, `DtcsCode`, `RxDtcsCode`, `DtcsPolarity`, `CrossMode`) and written back. They never replace a value the channel actually uses.

On write the model's (transmit, receive) pair picks the simplest form: none/none = blank; CTCSS transmit only = `Tone`; the same CTCSS both ways = `TSQL`; DCS both ways with the same code = `DTCS` (polarities may differ); everything else = `Cross` with the matching `CrossMode`. The forms are equivalent where CHIRP has two spellings (`Cross`/`Tone->Tone` with equal tones is read as, and written back as, `TSQL`; likewise for `DTCS`). A receive tone with no transmit tone cannot be `TSQL` or `Tone`, so it is `Cross` with `->Tone` or `->DTCS`.

Reverse tone squelch (`TSQL-R`, `DTCS-R`: open on *absence* of the tone) has no equivalent in the model. Such a row is kept as a channel **without tones** and reported (`P0004`, warning). Opening the squelch without a tone is the safe direction for reception; the transmit tone is lost too, which makes the channel fail to open a tone-access repeater rather than transmit something unintended.

AM rows have no tones in plungle's model: their `Tone` and tone columns are kept as extras and written back unchanged, and a `Tone` other than blank is reported (`P0008`, warning) because it is ignored for other radios.

A tone or code that cannot be read (a CTCSS frequency that is not a number or outside 50-300 Hz, a DCS code that is not octal, a polarity letter other than `N`/`R`, an unknown `CrossMode`) gives `P0004` and no tone for that direction. CHIRP's CTCSS list has 50 standard tones (67.0-254.1 Hz); plungle accepts any value from 50.0 to 300.0 Hz and writes it with one decimal. Whether CHIRP accepts DCS codes outside its list of 104 codes on import is `??`.

## Power

CHIRP stores a power as a label chosen by the radio driver. CSV exports from radios with a generic wattage list show `50W` (whole watts from 10 W) or `5.0W` (one decimal below 10 W) (source `AutoNamedPowerLevel`: `'%iW' if watts >= 10 else '%.1fW'`); the fixture has `0.1W` ... `50W`.

* Read: a number with an optional `W` (any spacing, like CHIRP's `parse_power`) is converted **exactly** to milliwatts (`2.5W` = 2500 mW, `0.25W` = 250 mW). Blank = default power. Anything else (`Low`, `High`, `Mid`, `0W`, `abc`) is read as the default power, reported (`P0008`, warning: the level is unknown and a target will use its own default or lowest level), and kept as extra `Power` so a same-driver round trip writes the label back.
* Write: `Power::Milliwatts` is written in CHIRP's style when it can be shown exactly (`50W`, `10W`, `5.0W`, `0.5W`), otherwise with its exact decimals (`0.25W`, `12.5W`); CHIRP reads those. The default power is blank (or the kept label). **A blank power is inferred to be accepted by CHIRP** (the CSV loader gives an empty power its default level, per the source summary), not verified. plungle does not choose a power for the user. Which levels a radio really has is up to CHIRP's radio driver at import time, which picks its nearest level (`??`; it may pick a higher one).
* Legacy wrote the default power as `5.0` (no `W`), and failed on anything it could not parse.

## Encoding and syntax

| Aspect | Value |
| --- | --- |
| Encoding | **UTF-8 without BOM** (source: `open(..., "w", newline='', encoding='utf-8')` when saving; `utf-8-sig` when loading, so a BOM is tolerated on input). The fixture is ASCII. plungle reads a BOM or valid UTF-8, else Windows-1252 (what a spreadsheet saves on Windows), unless `--encoding`/the web setting says otherwise; it writes UTF-8 without BOM. Every character is representable, so there is no transliteration; radios have their own name character limits, which CHIRP applies on import. |
| Line endings | CHIRP uses Python's `csv` module with `newline=''` and no explicit `lineterminator`, so the default `\r\n` applies (source; not confirmed against a fresh export because git normalized the fixture to LF, see CONTINUITY.md). plungle writes **CRLF** (one constant, `LINE_ENDING` in `chirp.rs`), and reads LF or CRLF. Legacy wrote LF. |
| Delimiter | Comma. plungle also reads a `;`-delimited file with decimal commas (a spreadsheet in some locales); it always writes commas. |
| Quoting | Minimal (Python default): only fields with a comma, quote or line break are quoted, quotes doubled. The fixture has no quoted field. |
| Header row | Always present, exact spelling above. |
| Trailing delimiters | The row has all 21 cells; the last five are usually empty (`,,,,`). |
| Number formats | Frequency and offset: MHz with 6 decimals. Tones: one decimal. DCS: three digits. `TStep`: two decimals. |
| File name | Any name ending in `.csv` (CHIRP requires the extension, source `match_model`). plungle writes `chirp.csv`. |
| Row order | The channel order; CHIRP exports in memory order. Empty memories are not written, which is why `Location` can have gaps. |

If the package has several `.csv` files, the first one that looks like CHIRP's (shortest path first) is read and the others are listed as unused (`F0003`, info). A lone `.csv` without the CHIRP header is still read, so a wrong file gives "missing column" errors instead of "no file".

## Limits

CHIRP itself has no limits; the radio it programs does, and the driver cannot know which radio that is. The declared limits are therefore only the modes:

| Limit | Value | Source |
| --- | --- | --- |
| Modes | FM and AM (`ModeKind::Fm`, `Am`) | Driver scope. DMR channels fail the pre-check (`V0301`) and are left out when generating (`C0004`). |
| Channels, name length, frequency ranges, zones, lists | none declared | CHIRP imposes none in the CSV; the radio does. CHIRP reports what it could not import. |

## What the plungle driver does (decisions)

* **Rows**: a row with a mode outside FM/NFM/AM (`P0005`, warning), an unreadable or zero frequency, a duplex or offset that cannot give a transmit frequency (`P0005`, error) is skipped. Any other bad value is replaced by a safe default and reported (`P0004`): no tone, no skip, the row's position as location.
* **Generation**: DMR channels are left out in one `C0004` error that counts and names them. AM channels are written as `AM`. A bandwidth other than 12.5/25 kHz is written as `NFM` (next narrower) with `C0001`. TX permit other than "always" is reported (`C0001`: the channel transmits whenever PTT is pressed).
* **Not written, information only** (`C0006`): zones, scan lists, talkgroups, talkgroup lists, radio IDs (one message with counts); squelch levels and timeouts (one message with a channel count); zone-skip flags without all-skip.
* **Timeouts and squelch** read as the default; CHIRP has neither.
* **Extras** (`extras["chirp_generic"]` on the channel): `Location`, `Offset`, `Duplex` (= `split`), `Skip` (= `P`), `Power` (a label), `TStep`, `Comment`, `URCALL`, `RPT1CALL`, `RPT2CALL`, `DVCODE`, the unused tone columns, unknown columns. They are stored only when they differ from CHIRP's default, so a normal export has none.
* **Messages** quote at most 60 characters of file content.

## Legacy comparison

Run 2026-12-12: `plungle parse chirp_generic fixtures/chirp_generic/basic.csv x.json` on the legacy build (`legacy/`, run from there) and on the new core, and `generate` back.

* The fixture: legacy and the new driver read the same 20 channels (name, RX, TX, receive-only, power, bandwidth, skip, both tones: no difference) and both regenerate the fixture. Legacy writes LF (the file matches the fixture byte for byte); the new driver writes CRLF (identical once CR is removed).
* Differences, on files other than the fixture (all intended):
  * Legacy panics on a power such as `Low`, a mode other than FM/NFM (it prints an error and skips the row; AM is not read at all), an unknown tone mode, or a missing column. The new driver reports and continues.
  * Legacy numbers channels `Location + 1` and writes `index - 1`; the new driver keeps `Location` (extras) when it is not the position from 0.
  * Legacy writes `0.600000` as the offset for every simplex or receive-only channel; the new driver writes what the import found (extras) or `0.600000`.
  * Legacy writes `split` when TX and RX are more than 15% apart; the new driver uses CHIRP's 70 MHz rule.
  * Legacy writes unused tone columns as defaults always; the new driver keeps what the import found.
  * Legacy writes `Power::Default` as `5.0`; the new driver writes blank. Legacy drops every channel that is not FM with a message on stderr; the new driver reports it as a diagnostic and writes AM channels.
  * Legacy treats `Skip` `S` as skip-all; the new driver does too (`P` is kept).

## Verified vs inferred

Verified from the fixture and CHIRP's source: the header and column order, every value spelling in the fixture (all `CrossMode`s except `Tone->`, all `Duplex` values, `FM`/`NFM`, `S`, power labels), the unused-column defaults, the tone-column semantics (consistent between the wiki, the fixture, and the legacy driver), the power label format, the 70 MHz split rule, UTF-8 output without BOM, the CRLF default of Python's `csv` module, comment lines, the `Location` header test, 6-decimal frequencies.

Inferred (`??`): the CHIRP menu names and import dialog (from memory), CHIRP accepting a blank power or non-wattage-labelled power such as `0.25W` on import, `off` meaning "do not transmit" when imported into a radio, what CHIRP does with a CRLF-less or BOM file (the source tolerates both), what CHIRP does when two imported channels have the same location, how an imported name is truncated or its characters replaced by a radio driver, DCS codes outside CHIRP's 104, and whether a real export from a radio has other unused-column values (handled via extras).

## Manual verification checklist

Run with a CHIRP build and ideally a radio:

1. Import a `chirp.csv` generated from the fixture (File > Import from file...) into an image of any analog radio: the channels appear with the right names, frequencies, offsets and tones; CHIRP shows no import errors. Note the CHIRP version.
2. Check each tone mode in CHIRP's memory editor: Tone, TSQL, DTCS, and all Cross modes show the same tone mode, tones, codes and polarity as in the source codeplug.
3. Check `off`, `split`, `+`, `-` channels (the 33cm split channel and the 23cm RX-only channel of the fixture).
4. Import a file with a blank `Power` and one with `0.25W`: CHIRP accepts them, and what power it picks.
5. Export from CHIRP again and compare with a plungle round trip (line endings: CRLF or LF; byte-identical?).
6. Import a file with a non-ASCII name and a 20-character name: note what CHIRP does.
7. Import a file with `Location` gaps and clashes.
8. Upload to a radio, and verify frequency, offset, tones and power with a service monitor or a second radio before transmitting.

## Sources

* Fixture: `fixtures/chirp_generic/basic.csv` (CHIRP next-20241108).
* CHIRP source (read 2026-12-12, GPL): https://github.com/kk7ds/chirp, `chirp/chirp_common.py` (`Memory.CSV_FORMAT`, `to_csv`, `TONE_MODES`, `CROSS_MODES`, `split_to_offset`, `parse_power`, `AutoNamedPowerLevel`) and `chirp/drivers/generic_csv.py` (loading with `utf-8-sig`, saving with `newline=''`, `encoding='utf-8'`, comments, header detection).
* CHIRP wiki: https://chirpmyradio.com/projects/chirp/wiki/MemoryEditorColumns, https://chirpmyradio.com/projects/chirp/wiki/DevelopersToneModes.
* Legacy code: `legacy/src/radios/chirp_generic.rs`.
