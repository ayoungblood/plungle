# docs/radios/qdmr

`qdmr` reads and writes the **qdmr YAML** codeplug that **qdmr** by DM3MAT (https://dm3mat.darc.de/qdmr/) saves and opens. The same file is written by its command-line tool `dmrconf`. qdmr supports many radios from several vendors (the list is at https://dm3mat.darc.de/qdmr/#dev). Only the FM, DMR and AM channels, zones, contacts, group lists, scan lists and radio IDs are converted; everything else qdmr stores is kept as data (see below).

The file format is shared with the [`radiofoundry`](radiofoundry.md) driver, which reads the same kind of file from the RadioFoundry Codeplug Editor. Format details common to both (the YAML rules, the layout) are in [radiofoundry.md](radiofoundry.md); this page covers what is different for plain qdmr.

Evidence levels: **example** (qdmr's own YAML examples and exports), **manual** (DM3MAT's manual, https://dm3mat.darc.de/qdmr/manual/), **inferred** (not stated by either). Nothing on this page has been run through `dmrconf verify` or loaded into qdmr, and nothing has been written to a radio. See "Verified vs inferred and unknown".

Versions: plungle writes `version: 0.15.1` (the latest qdmr release checked, 2026-06-20). The fixtures in `fixtures/qdmr/` are qdmr 0.11.2 exports.

## Supported radios

qdmr's README lists these families (the qdmr site has the full, current list). plungle does not check a radio model; qdmr checks the file against the model you choose when it writes it.

* OpenGD77 / OpenRD5R, OpenUV390
* Radioddity GD-77 / GD-73, Baofeng / Radioddity RD-5R
* TYT MD-390 / Retevis RT8, MD-UV380, MD-UV390 / Retevis RT3S, MD-2017 / Retevis RT82
* AnyTone AT-D878UV, AT-D868UVE, AT-D578UV, AT-D168UV
* BTECH DM-1701 / Retevis RT84, Baofeng BF-1801A6 / DM-32UV
* and others

## Exporting from qdmr

1. Open qdmr and read the codeplug from the radio, or open a file.
2. Choose **Save codeplug** and save it as a `.yaml` file. Or, from a terminal, run `dmrconf --radio <model> read codeplug.yaml`.
3. Give plungle that file. plungle picks the YAML file that looks like qdmr when a folder has several.

## Importing into qdmr

1. In qdmr choose **Open codeplug** and select the generated `codeplug.yaml`. Or use `dmrconf` with the file.
2. Check the codeplug. qdmr checks it against your radio's limits (channel count, name length, frequencies, and so on) when it verifies or writes it. plungle does not check these.
3. Write the codeplug to the radio from qdmr (`dmrconf write`).

## What is kept

"Kept" means the value survives a plungle round trip through qdmr. "Written" means plungle writes it; qdmr's use of it is unverified.

| Item | Kept | Notes |
| --- | --- | --- |
| FM, DMR and AM channels: name, RX and TX frequency, RX only, tones, squelch, bandwidth, power, TX timeout, color code, timeslot, contact, group list, radio ID | yes | AM channels only with the AM rules below |
| Channel TX admit (`admit`) | yes | `Always`, `Free`, `Tone` (FM), `ColorCode` (DMR) |
| Scan lists | yes | written with `scanListRef` on each channel |
| Contacts (group, private, all call) with `ring`, DTMF contacts, radio IDs, group lists, zones | yes | |
| `settings` (boot text, mic level, speech, VOX, GNSS, DMR hang times, ...) | yes, as data | copied as read, except `defaultID`, which follows the radio IDs |
| `positioning`, `roamingChannels`, `roamingZones`, `commercial` (encryption keys), `sms` | yes, as data | copied as read; plungle does not interpret them |
| Channel keys plungle does not model (`vox`, `extended`, `aprs`, `encryptionKey`, `openGD77`, ...) | yes, as data | copied as read; `openGD77` kept only when it has something in it |
| A top-level `radioFoundry` block (only in a file that had one) | yes, as data | copied as read; plungle does not interpret it |
| `timeout: infinite` in a file | read as off | plungle writes `0` for off |

Kept data is written back only by the same driver. Converting a qdmr file to `radiofoundry` (or back) goes through plungle's shared model, which does not carry the kept settings, sections, the `radioFoundry` block or the channel extras.

## Limits and checks

plungle declares **no limits** for qdmr. It does not warn about the number of channels, zones or contacts, the length of names, or frequency ranges, and it does not truncate or drop anything for a limit. qdmr checks these per radio model when it verifies or writes the codeplug. A codeplug that plungle writes can therefore fail in qdmr; the error comes from qdmr.

plungle still reports what it changes itself (see the next section), and it still reports unreadable values and dangling references as diagnostics.

## Conversion rules

* **TX timeout.** Written as plain seconds (`timeout: 180`). `0` (or off) is written as `0`, which qdmr reads as off. Reading accepts plain seconds, units (`3 min`, `45 s`, `500 ms`, `1 h`), `0`, `off`, `none`, `disabled` and `infinite`. plungle never writes `infinite`.
* **Squelch.** qdmr levels 0 to 10. Read: 1 to 10 are 10 % to 100 %, and 0 is **open squelch** (not the radio's default). Write: rounded to the nearest 10 %; 0 % is written as 0. Only `!default` means the global setting.
* **Power.** qdmr names levels (`Min`, `Low`, `Mid`, `High`, `Max`) with no wattage in the file. A level read from a qdmr file is written back unchanged. A power in watts (from another CPS) is written as the highest level estimated not to exceed it, using the RadioFoundry editor's estimates (Min 1 W, Low 2 W, Mid 5 W, High 10 W): under 2 W `Min`, 2 to under 5 W `Low`, 5 to under 10 W `Mid`, 10 W and up `High`; `Max` is never chosen (the same as `radiofoundry`). Every such change is reported.
* **Frequencies.** Written in MHz with the unit (`146.52 MHz`), on the 10 Hz grid. Finer values are rounded and reported.
* **Tones.** CTCSS as `{ctcss: 67 Hz}`; DCS as the code's digits without leading zeros, with a minus sign for an inverted code (`{dcs: 23}`, `{dcs: -754}`). Reading also accepts `{ctcss: 67}`, `{ctcss: 67.0 Hz}` and `{dcs: i037}` (`i` means inverted, as a minus sign does). No tone is `~`.
* **TX admit.** Kept. A value the channel type does not have (for example `Tone` on a DMR channel) is written as `Free` and reported.
* **AM channels.** Written as `am:`. A receive-only AM channel has `txFrequency: ~`, as in qdmr's own AM example (example, qdmr 0.14.0). Reading `txFrequency: ~` is accepted only for receive-only channels; any other channel without a TX frequency is made receive only and reported.
* **Scan lists.** Written with `scanListRef` on each channel. Reading accepts `scanList` as well.
* **Radio IDs.** Channels refer to radio IDs by `radioId`. Reading accepts `radioID` too.
* **Names and ids.** Names are kept in full (no cut-off). Control characters are replaced and reported. Element ids are kept so references inside kept blocks still work.

## Detection (auto-detect)

A file with a top-level `radioFoundry` key is detected as `radiofoundry` with certainty, and as `qdmr` as likely. A file with `version` and `channels` but no `radioFoundry` key is detected as `qdmr` with certainty, and as `radiofoundry` as likely. A file with `channels` and `radioIDs` or `contacts` but no `version` is likely for both, and a tie goes to `radiofoundry` (it is registered first). Set the driver by hand if the file is one of those.

## Verified vs inferred and unknown

Tested against plungle's own fixtures and tests (`crates/plungle-core/tests/qdmr.rs`), not against qdmr:

* The reading and writing rules above, the round trips, and the detection ranks are covered by those tests. Generated YAML is checked by an independent YAML loader in the tests.

Not verified (nothing was run through qdmr):

* **Nothing has been run through `dmrconf verify`, loaded into qdmr, or written to a radio.**
* The DCS numeric base (written as octal digits, inferred from the qdmr fixtures and the manual's examples).
* The power estimates (the RadioFoundry editor's; qdmr's wattage per level depends on the radio).
* The `dmrconf` command line in the export text is taken from plungle's driver text, not from `dmrconf --help`.

Unknown (to test against qdmr 0.15.1):

* Whether qdmr 0.15.1 reads the old element names `digital:` / `analog:` (plungle reads them; qdmr's exports from 0.11 use them). plungle writes `dmr:` and `fm:`.
* Whether qdmr reads `radioID` as well as `radioId`, and `scanList` as well as `scanListRef`. plungle writes `radioId` and `scanListRef`, as qdmr's 0.14 and 0.15 examples do.
* The GNSS key: `fixedPositionEnabled` (examples) or `fixedLocationEnabled` (manual). plungle copies whichever the file has.
* `settings.tot`: present in qdmr 0.15.0 test files, not in the manual. plungle copies it as data.
* `vox: off` (a string, seen in a 0.14.1 example) versus `vox: 0`. plungle copies the value as read, and writes `vox: !default` when none was read.
* Whether qdmr accepts `dcs: i037`, and the exact DCS numeric base.
* Whether qdmr ignores the `radioFoundry` block and unknown keys. plungle copies both as read.
* Whether the AM channel keys plungle writes (`rxOnly`, `rxFrequency`, `txFrequency: ~`, `squelch`) are the ones qdmr expects for AM. The only AM example is one qdmr 0.14.0 file.
* Whether qdmr writes `version: 0.15.1` itself (no example has it).
* Per-model limits (channels, zones, names, frequency bands). Not in the manual, and plungle does not check them.

---

# Driver notes

`drivers/qdmr.rs` has a `Dialect` value `QDMR` next to `RADIOFOUNDRY`. Both use the same reader and writer (`drivers/qdmr/{read,write,yaml}.rs`). The fields that differ:

| Field | `QDMR` | `RADIOFOUNDRY` | Used by |
| --- | --- | --- | --- |
| `squelch_zero_is_open` | `true` | `false` | squelch read and write |
| `am_channels` | `true` (`am:` is read, written) | `false` | channel kind on read; writer reports AM channels otherwise |
| `scan_list_key` | `scanListRef` | `scanList` | channel scan list key on write (both are read) |
| `always_opengd77_block` | `false` (only non-default keys) | `true` | `openGD77` block on write |
| `timeouts` | `Seconds` | `Steps15` | TX timeout on write |
| `ignores_admit` | `false` | `true` | admit on write |
| `ignores_scan_lists` | `false` | `true` | scan list warning on write |
| `detect` (marked / versioned / loose) | Likely / Certain / Likely | Certain / Likely / Likely | `detect_file` |
| `limits` | no ranges, no counts, modes FM, DMR, AM | RadioFoundry's limits | limit checks on write |

Detection and ties: `ops::detect` sorts by rank with a stable sort over `drivers::all()`, so an equal rank goes to the driver listed first (`radiofoundry`, then `qdmr`).

Extras: kept data goes in `extras["qdmr"]` (driver id), so it never crosses to `radiofoundry`. Keys are the same as in [radiofoundry.md](radiofoundry.md#extras).

Shared reader leniency added with this driver (affects both): `dcs: i037` (read as inverted) and `txFrequency: ~` on receive-only channels are read. For any other channel, `~` makes it receive only with a diagnostic.

Sources: qdmr site https://dm3mat.darc.de/qdmr/ (manual chapters 3, 4, 5, 7), qdmr releases https://github.com/hmatuschek/qdmr/releases, qdmr examples (`examples/`, `test/data/`, read as YAML only). Format notes from these: scratchpad research file, 2026-12-13. Fixtures: `fixtures/qdmr/` (qdmr 0.11.2, real exports).
