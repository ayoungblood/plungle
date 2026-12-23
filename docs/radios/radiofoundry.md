# docs/radios/radiofoundry

`radiofoundry` reads and writes the **qdmr YAML** file that the **RadioFoundry Codeplug Editor** (https://radiofoundry.org/codeplug/) opens and saves. The editor is the programmer for RadioFoundry's open multi-mode firmware. The file is qdmr's "extensible codeplug" (qdmr by DM3MAT, https://dm3mat.darc.de/qdmr/), which the editor reads and writes too. Only the FM and DMR channels, zones, contacts, group lists and radio IDs are converted; everything else is kept as data (see below).

Evidence levels used on this page: **editor** (checked in the RadioFoundry Codeplug Editor, build 99a4c0ca, 2026-12-22), **fixture** (`fixtures/radiofoundry/basic.yaml`, `enumerate.yaml`, `modes.yaml` and `default.yaml`, saved by that editor; `fixtures/radiofoundry/ham-*.yaml`, two hand-written examples from RadioFoundry's repository, MIT; `fixtures/qdmr/`, real qdmr 0.11.2 exports), **spec** (RadioFoundry's published qdmr YAML spec, https://radiofoundry.org/docs/spec/qdmr-yaml.html, checked 2026-12-13), and **(inferred)**. Nothing has been written to a radio. See "Verified vs inferred".

Versions: the editor (build 99a4c0ca) writes `version: 0.15.1`, the version plungle writes. The qdmr fixtures are 0.11.2.

## Plain qdmr

The same file format is read and written by qdmr itself (DM3MAT's program and `dmrconf`), for a much longer list of radios. Use the [`qdmr`](qdmr.md) driver for those; use this one for the RadioFoundry Codeplug Editor. The two drivers differ in limits (this driver declares RadioFoundry's limits, `qdmr` declares none), squelch 0, TX admit and scan lists, and in which of them a file is detected as (a `radioFoundry` block means RadioFoundry). A file from either program can be opened by the other driver, with the differences above.

## Supported radios

RadioFoundry's list marks these as **Supported** (https://radiofoundry.org/radios/index.html, checked 2026-12-13). Radios marked "In development", "In progress" or "Planned" there are not covered:

* Baofeng DM-32UV
* Baofeng DM-1701, Retevis RT84
* Baofeng DM-1801 Pro, Baofeng DM-1801
* Radioddity DB25-D PRO, Kydera CDR-300UV
* TYT MD-380, TYT MD-390, Retevis RT3
* TYT MD-UV380, TYT MD-UV390, TYT MD-UV390 Plus 10 W
* Retevis RT3S
* TYT MD-9600, Retevis RT90
* Retevis RT10 (its band is 902-928 MHz, see "Frequencies")

## Exporting from the Codeplug Editor

1. Open https://radiofoundry.org/codeplug/ and either read the codeplug from the radio or open a file.
2. Choose **Save > qdmr YAML (.yaml)**. The editor names the file after the codeplug and the time, like `codeplug-2026-12-22-2215.yaml`.
3. Give plungle that file. plungle picks the file that looks like qdmr when a folder has several YAML files.

## Importing into the Codeplug Editor

1. Open https://radiofoundry.org/codeplug/ and choose **Open File**, then select the generated `codeplug.yaml`.
2. Check the result. The editor says how many channels, zones and contacts it imported and lists anything it changed or left out (for plungle's files, only scan lists, which it drops). Check the **Problems** tab: the editor refuses to save or write a codeplug with errors there. Then write the codeplug to the radio.

The import replaces the open codeplug's channels, zones, contacts, DTMF contacts, RX group lists and APRS tables, and the settings plungle writes (spec 3.1, 4). The VFOs lose their contact, list and APRS references. The systems and radio-wide records (Tier III, P25, NXDN) are replaced only when the file has a `radioFoundry` block; plungle keeps that block from the file it read, so it is present only when the source file had one.

## What is kept and what is dropped

"Kept" means the value survives a plungle round trip. "Editor" is what the RadioFoundry editor does with it, from spec sections 3 and 4.

| Item | In plungle | Written by plungle | Editor |
| --- | --- | --- | --- |
| FM and DMR channels: name, RX/TX frequency, tones, bandwidth, squelch, power, TX timeout, RX only, color code, timeslot, contact, RX group list, channel DMR ID | kept | kept (limits and rounding below) | used |
| Channel TX admit (`admit`) | kept | written as read | dropped on import, so the radio transmits whenever PTT is pressed (reported on write) |
| Scan lists | kept | written | dropped (reported on write: "will not reach the radio through the editor") |
| Contacts (group, private, all call), radio IDs, RX group lists (first 32 contacts), zones | kept | kept | used |
| Zones with channels in both A and B | read as two zones, `<name> A` and `<name> B` | written as one zone | - |
| Power level names (`Min` to `Max`) | kept as the level name | written back as read, or chosen from watts (see below) | used |
| Channel `openGD77` keys (scan skip, beep, power save, location, talker alias, ...) and `vox` | kept as data | kept | used or ignored |
| Top-level `positioning`, `roaming`, `commercial`, `sms`, `encryptionKeys`, and the channel and top-level `radioFoundry` blocks | kept as data, copied verbatim | kept | `encryptionKeys`, `roaming`, `sms` and DMR position reports are dropped; `radioFoundry` is used |
| Channel `mode` inside `radioFoundry` (Tier III, P25, P25 trunked, NXDN, DMR AES, YSF) and Accept Invalid CRC | not supported yet: the channel is read as a plain FM or DMR channel, with a warning (`P0008`) for each one. **Converted to another format, it becomes an ordinary FM or DMR channel that may transmit**, even when the editor does not transmit on it (`transmit: false`, which the warning names) | kept as data | used |
| Other `settings` (boot text, audio, GNSS, ...) | kept as data, except `defaultID` | kept | used |
| SFR settings | not in the file | not written | - |

## Limits

| Item | Limit |
| --- | --- |
| Channels | 1024 |
| Zones | 68, each up to 80 channels |
| Contacts (talkgroups) | 1024 |
| RX group lists | 76, each up to 32 contacts |
| Channel, zone, contact and group list names | 16 characters |
| Radio ID names | 8 characters |
| Scan lists | none declared (written, but the editor ignores them) |
| Modes | FM and DMR only; AM channels are left out; P25, NXDN, YSF, DMR AES and trunked channels are read as plain channels (see above) |

Names that are too long are cut and reported. Control characters in names become spaces (reported).

## Conversion decisions

* **Power.** The editor's levels (Min, Low, Mid, High, Max) have no wattage in the file. A level read from the file is written back unchanged. A power in watts from another CPS is written as the highest level whose wattage does not exceed it, using the editor's own estimates (its CHIRP export: Min 1 W, Low 2 W, Mid 5 W, High and Max 10 W): under 2 W Min, 2 to under 5 W Low, 5 to under 10 W Mid, 10 W and up High. Max is never chosen. Under 1 W, Min is more than requested; that is said in the report. Every change is reported.
* **TX timeout.** The editor stores the timeout as a byte of 15 s steps (15 s to 3825 s). plungle rounds down to a 15 s step, never below 15 s, and writes whole minutes as `N min`. The editor has no "no timeout" setting: a channel with no timeout (off or 0) is written as the radio's default (`!default`), and this is reported.
* **Squelch.** qdmr levels 0 to 10. Read: 1 to 10 become 10% to 100%; 0 and `!default` become the radio's default. Write: rounded to the nearest 10%, and 0% is written as level 1 (reported, because the editor reads 0 as "default").
* **Frequencies.** The editor stores frequencies in 10 Hz steps. Finer values are rounded and reported.
* **Frequency ranges.** The range differs per radio (most cover 136-174 and 400-480 MHz; the MD-380 has one band; the DM-1801 tops out at 470 MHz; the RT10 is 902-928 MHz), so the driver declares none and leaves no channel out. Frequencies outside the bandplan's bands are reported by the bandplan check, as for every format. The editor cannot store a frequency of 1 GHz or more (the channel record holds 8 digits in 10 Hz steps): such a channel is written with a warning (`V0302`), and the editor shows it as an error and refuses to save or write the codeplug until it is changed or deleted (editor). The editor checks the radio's bands only once a radio is connected.
* **Tones.** CTCSS is written as Hz text (`{ctcss: 67 Hz}`). DCS codes are octal digits (`023`); an inverted code is negative (`-754`). DCS is read as octal (inferred, see below).
* **Zones.** Read: a zone with channels in A and B becomes two zones; one list only becomes one zone. Write: each zone is written as list A, with list B empty.
* **Element ids.** Each channel's qdmr id is kept, so references inside `radioFoundry` blocks (system, fallback channel) still point at the right channel after a round trip.
* **File spelling.** Files from qdmr 0.11 (`analog`, `digital`, `!<!default>`) read the same as 0.15 files. plungle writes `fm`, `dmr` and `!default ""`, with `version: 0.15.1`.

## Verified vs inferred

Verified in the Codeplug Editor (build 99a4c0ca, 2026-12-22):

* The editor's own exports (`fixtures/radiofoundry/basic.yaml`, `enumerate.yaml` with every plain channel, contact, zone and APRS setting, `modes.yaml` with every channel kind and system type, and `default.yaml`, a new codeplug) read without problems.
* Writing those back with plungle and opening the result in the editor gives no import notes, and the editor saves exactly the original file again. DCS codes, tones, squelch levels, timeouts, power names and the `radioFoundry` blocks all survive.
* Files converted from the Anytone, OpenGD77, CHIRP and qdmr fixtures open in the editor. Its only note is that scan lists are dropped. The CHIRP fixture's 23 cm channels are errors in the editor (see "Frequency ranges").
* The tests in `crates/plungle-core/tests/radiofoundry.rs` repeat the plungle side of this with the fixtures; the editor side was run by hand.

Not verified:

* **Nothing has been written to a radio**, and nothing has been loaded into qdmr.
* The power estimates are the editor's (its CHIRP export), not measured; the real wattage of each level depends on the radio.
* The per-radio frequency ranges come from RadioFoundry's radio list, not from the radios.
* The extras format (YAML text kept in `extras`) is plungle's own design.

## Sources

* RadioFoundry qdmr YAML spec: https://radiofoundry.org/docs/spec/qdmr-yaml.html (checked 2026-12-13)
* RadioFoundry radio list: https://radiofoundry.org/radios/index.html (checked 2026-12-13)
* RadioFoundry Codeplug Editor: https://radiofoundry.org/codeplug/
* qdmr (DM3MAT): https://dm3mat.darc.de/qdmr/
* Fixtures: `fixtures/radiofoundry/` (Codeplug Editor build 99a4c0ca exports; `ham-*.yaml` are RadioFoundry examples, MIT), `fixtures/qdmr/` (qdmr 0.11.2)

---

# Driver specification

## File

One file, `codeplug.yaml` (`OUTPUT_FILE`). The reader accepts any `.yaml` or `.yml` file and picks the one that looks like qdmr (a `radioFoundry` key, or `version` plus `channels`), shortest path first.

## Reading

`yaml.rs` builds the tree from `saphyr-parser`'s event stream, not from saphyr's loader. Two reasons (from the code's module docs): scalars keep their source text (a channel named `0201` must not become 201), and nesting depth and size are limited while the tree is built. Input limits: 16 MiB, nesting depth 24, 2,000,000 nodes. Anchors, aliases and several documents are refused. Saphyr's full loader is used only in tests, as an independent check.

## Writing

Top-level keys in qdmr's order: `version`, `settings`, `radioIDs`, `contacts`, `groupLists`, `channels`, `zones`, `scanLists` (only when there are some), then kept sections, with `radioFoundry` last. Strings are quoted only when the plain form would read back as something else (see `yaml::quote`).

## Extras

Kept data goes in `extras["radiofoundry"]` as YAML text (one-line flow form, read back by the parser):

* codeplug: `version`; `settings.<key>`; each other top-level section under its own name; `contacts.dtmf`.
* channel: `id` (the qdmr element id), `power` (the level name), `openGD77.<key>` (only when not the default), and every other key plungle does not model (`vox`, `aprs`, `radioFoundry`, ...).
* contact: `openGD77.<key>` and unmodeled keys. Scan list: unmodeled keys.

## Dialects

`drivers/qdmr.rs` has a `Dialect` (limits, what the program ignores, squelch and TX timeout rules, detection ranks, and more) for each program that uses the format: a static `RADIOFOUNDRY` value here, and `QDMR` for plain qdmr (`qdmr` driver, see [qdmr.md](qdmr.md) for its operator notes and dialect table). Both drivers use the same reader and writer.
