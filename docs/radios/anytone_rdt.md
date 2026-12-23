# docs/radios/anytone_rdt

Five drivers read and write the codeplug files (`.rdt`) that the **Anytone CPS** (customer programming software) saves with **File > Save**. Each driver handles one radio model and the one file revision plungle has a sample of:

| Driver | Radio | File revision | Sample (`fixtures/anytone_d878uv/`) |
| --- | --- | --- | --- |
| `anytone_d878uv_rdt` | AT-D878UV | V1299 (D878UV CPS 3.04) | `basic.rdt` |
| `anytone_d878uvii_rdt` | AT-D878UVII | V1300 | `rmham_anytone_2024-11-27/RMHAM_Anytone_878_Sample_2024-11-27.rdt` |
| `anytone_d578uv_rdt` | AT-D578UV | V1053 | `.../RMHAM_Anytone_578_Sample_2024-11-27.rdt` |
| `anytone_d868uv_rdt` | AT-D868UVE | V1244 | `.../RMHAM_Anytone_868_Sample_2024-11-27.rdt` |
| `anytone_d168uv_rdt` | AT-D168UV | V1290 | `.../RMHAM_Anytone_168_Sample_2024-11-27.rdt` |

Anytone has not published the format. plungle's knowledge of it comes from these five files and the CSV exports of two of them (`basic/` and `rmham.../Export/`, the latter from the D578UV CPS). **No file written by plungle has been opened in a CPS yet**, and whether the CPS checks a file beyond its revision is unknown. Open every generated file in the CPS and check it before writing it to a radio.

Evidence levels used on this page: **verified** (every record of the samples matches the CSV export of the same codeplug), **fixture** (seen in the samples, no CSV to compare), **inferred** (reasoned, not seen) and `??` (unknown).

## What it supports

* Everything the [anytone_x78](anytone_x78.md) CSV driver converts: FM and DMR channels (name, frequencies, bandwidth, CTCSS/DCS, power, receive-only, TX permit, color code, timeslot, contact, RX group list, radio ID, scan list), zones, scan lists, DMR contacts, RX group lists and radio IDs.
* Everything else in the file is kept byte for byte when the same driver writes the codeplug back: radio settings, APRS, roaming, hotkeys, the FM broadcast list, every other channel setting, scan list timing, a zone's A/B channels and hide flag, the VFO A/B channels. Reading a sample and writing it again reproduces it exactly (tested, also through plungle JSON).
* Only the revision in the table is accepted. A file from another CPS release is detected (as "possible") and rejected with a message naming its revision and the supported ones. The layout moves between releases, so reading other revisions would be guessing; export CSV files from the CPS instead (`anytone_x78`), or send plungle the file.

## Saving from the Anytone CPS

1. Open your codeplug in the CPS.
2. Choose **File > Save As** and save it as an `.rdt` file.
3. Give plungle that file.

## Opening in the Anytone CPS

1. In the CPS choose **File > Open** and open the generated file.
2. Check the channels. If the source was not an `.rdt` file of the same radio, also check every setting (Optional Setting, APRS, digital and analog settings, ...): they come from the driver's sample codeplug.
3. Save it, then write it to the radio.

## Limitations

* **Writing from another format starts from a sample.** A file must hold all radio settings, so a codeplug from another format (or another Anytone model) is written into the driver's sample file in place of its channels, zones, lists, contacts and radio IDs. The sample's settings (welcome text, APRS, roaming, FM broadcast channels, ...) stay; plungle says so (`C0007`). The D878UV sample is a CPS 3.04 default codeplug; the others are the RMHAM club sample of 2024-11-27. Section A (see below) is written empty.
* **Power levels** are Low / Mid / High / Turbo, mapped to 1 / 2.5 / 5 / 7 W as in the CSV driver (D878UV wattages, Turbo inferred). For the D578UV (a mobile), D868UV and D168UV the wattages are not verified; output from another format warns about this (`C0001`).
* Names hold at most 16 characters, stored as Windows-1252 (inferred: the samples are ASCII). Contact names are stored with 7 bits per character, so only ASCII is possible; other characters are replaced (`T0004`).
* Mixed analog/digital channel types (A+D, D+A) are read as their transmit mode (`P0008`); their byte values 2 and 3 are inferred (no sample has one).
* The analog address book must be empty: no sample has entries, so a file with some is not read.
* Like the CSV: one custom CTCSS tone per channel, no per-channel TX timeout, squelch level or scan skip flags (`C0006`), no AM.

---

# Driver specification

All numbers are little-endian. Frequencies are u32 in 10 Hz units. Names are up to 16 bytes, followed by a NUL only when shorter than 16 (verified, 30+ 16-character names), except RX group list names, which always end in a NUL (fixture).

## Container

| Offset | Size | Content | Evidence |
| --- | --- | --- | --- |
| 0 | 5 | revision, ASCII `Vnnnn` | fixture |
| 5 | 4 | u32: file length − 14 | fixture (all five) |
| 9 | 8 | model name, NUL-padded (`D878UV`, `D878UVII`, `D578UV`, `D868UVE`, `D168UV`) | fixture |
| 0x11 | 1 | model/band code (0x0e, 0x00, 0x12, 0x00, 0x07) | fixture, meaning `??` |
| 0x13 | 4 | `V101` | fixture |
| 0x17 | varies | radio settings (welcome texts, password, ...), opaque | fixture |
| end − 5 | 5 | the revision again | fixture |

The settings block holds variable-length texts (`WELCOME`/`ANYTONE` in basic, `RMHAM`/`SAMPLE` in the others), so where the sections below start varies between files of the same revision (0xe8 to 0xf0 in the samples). The driver finds it by trying each position from 0x40 to 0x200 and reading every section up to the RX group lists with strict checks (record indexes in order, channel slots increasing and ending with the VFO slots 4000/4001, plausible frequencies, printable names, members that exist, talkgroup numbering and byte count consistent). The first position that passes is used; in the samples it is the right one, and the only other one is the last byte of a non-empty section A (read as an empty one), which comes later.

## Sections, in file order

1. **A** (meaning `??`): u8 N, then N records of `u8 index, 7 × 0`. N is 0 in basic and 18 in every RMHAM file (18 is also their zone and RX group list count). Kept as bytes; written as N = 0 in a new file.
2. **Channels**: u16 count, then per channel 48 fixed bytes, the name, and a per-revision tail (27 bytes in V1299/V1300, 32 in V1053, 6 in V1244, 33 in V1290). Records are in slot order; slots may have gaps (basic: ..., 8, 10, ...), and the CPS's channel number is slot + 1. VFO A and B are slots 4000 and 4001, last.
3. **Radio IDs**: u8 count, then `u8 index, u24 DMR ID, name`.
4. **Zones**: u8 count, then `u8 index, u8 M, M × u16 channel slot, u16 A channel slot, u16 B channel slot, name`. The hide flag is one byte per zone after the last zone (V1299, V1300, V1053), one byte after each zone's name (V1290), or absent (V1244).
5. **Scan lists**: u8 count, then `u8 index, name, settings, u8 M, M × (u8 flag, u16 channel slot)`. Settings are 11 bytes (14 in V1053): 7 bytes of mode and priority channels (all 0 in the samples), then 4 timing bytes in 0.1 s (basic `14 1e 1f 1f` = look back 2.0/3.0 s, dropout 3.1 s, dwell 3.1 s, matching its CSV; RMHAM `05 05 01 01`; zeros in V1244/V1290), plus 3 more in V1053. The member flag is the position of the first zone holding the channel in V1244 and 0 elsewhere (fixture).
6. **Talkgroups**: u8 analog address book count (0 in every sample), u24 byte count (records + 1), the records, one 0 byte. A record is `u24 DMR ID, u16 number (position + 1), u8 flags, 6 texts`. Flags: 0x10 group call, 0x20 all call, 0 private call, 0x80 call alert (verified). The texts are packed: 7 bits per character, least significant bit first, each ended by a NUL, the whole rounded up to full bytes. The first text is the name; the second is sometimes `Unknown`; the others are empty in the samples (`??`).
7. **G**: 16 bytes (V1299, V1244) or 17 (others); holds FM broadcast data (0x2260 = 88.00 MHz). Kept as bytes.
8. **RX group lists**: u8 count, then `u8 index, name (with NUL), u8 M, M × u16 talkgroup position`.
9. **Rest**: everything else (20750 bytes in V1299/V1300, 20802 in V1053, 331 in V1244, 24020 in V1290), kept as bytes.

## Channel record (fixed part)

| Bytes | Field | Values | Evidence |
| --- | --- | --- | --- |
| 0-1 | slot | | verified |
| 2-5 | RX frequency | | verified |
| 6 | offset direction | 0 none, 1 +, 2 − | verified |
| 7-10 | offset | with direction 0: 0 in V1299, the RX frequency in the others | verified |
| 11 | type | 0 analog, 1 digital; 2 A+D, 3 D+A inferred | verified (0, 1) |
| 12 | power | 0 Low, 1 Mid, 2 High, 3 Turbo | verified (0-2), 3 inferred |
| 13 | bandwidth | 0 12.5 kHz, 1 25 kHz | verified |
| 15 | PTT prohibit | 0 off, 1 on | verified |
| 18 / 22 | decode / encode tone type | 0 off, 1 CTCSS, 2 DCS | verified |
| 19 / 23 | CTCSS index | 0 = 62.5 Hz, then the 50 standard tones from 67.0 to 254.1 Hz; 51 = custom | verified (list), 51 inferred |
| 20-21 / 24-25 | DCS | the octal code's value, + 0x200 if inverted | verified |
| 26-27 | custom CTCSS | 0.1 Hz | verified |
| 28-29 | contact | talkgroup position; analog channels hold 0 | verified |
| 30-31 | radio ID | radio ID position | verified |
| 32 | TX permit / busy lock | analog: 0 off, 1 different CDT, 2 channel free; digital: 0 always, 1 channel free, 2 different color code, 3 same color code | verified |
| 33 | squelch mode | 0 carrier, 1 CTCSS/DCS | verified |
| 34 | scan list | position, 0xff none | verified |
| 35 | RX group list | position + 1, 0 none | verified |
| 40 | color code | | verified |
| 41 | timeslot | 0 slot 1, 1 slot 2 | verified |

Bytes the CPS leaves from an earlier setting stay in the record (for example a DCS code behind a tone type of "off"); plungle keeps them. In the V1299/V1300 tail, byte 2 is Simplex/Through Mode, byte 12 DMR MODE and bytes 18-19 the 5-tone IDs (verified against one CSV each); the rest of the tail is 0 in the samples.

## How plungle keeps what it does not model

Extras under the driver id:

* Codeplug: `file name`, `settings`, `section A`, `section G`, `rest` and `VFO channels` (hex), `talkgroup end` (when not 0).
* Channel: `record` (the fixed part and tail in hex, with the modeled fields set to 0), only when it differs from the first channel of the same mode in the driver's sample; `slot` when the channel does not follow the previous one.
* Zone: `A channel` / `B channel` (the channel's id, or `slot N`) when not the first member; `hide` when not 0.
* Scan list: `settings` (hex) when not the sample's.
* Talkgroup: `text 2` to `text 6` when not empty; `flags` (hex) when bits beyond call type and alert are set.

A record's base is its kept `record`, else the sample's default; plungle then sets only the modeled fields. Without a receive tone, the decode and squelch bytes stay as kept (the CPS may hold a decode tone that carrier squelch ignores).

## Checklist (not yet done)

* Open a plungle-written file of each model in its CPS: one converted from CSV (sample template) and one round-tripped after edits.
* Find out what section A and the analog address book records hold, and whether the CPS needs section A filled in.
* Power levels in watts for the D578UV, D868UV and D168UV; Turbo on the D878UV.
* Samples of other revisions (each CPS release) and of the Alinco DJ-MD5 (`fixtures/alinco_dj-md5t/*.rdt`, revision V1243, not yet examined).
