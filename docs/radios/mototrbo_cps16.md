# docs/radios/mototrbo_cps16

`mototrbo_cps16` reads and writes codeplugs saved by **MOTOTRBO CPS 16** (the last Motorola CPS before CPS 2.0) for the Motorola XPR 7550 and XPR 7550e, and is meant to cover other MOTOTRBO radios that CPS 16 programs. It works on the XML document inside the CPS's encrypted `.ctb` file. plungle does not decrypt or encrypt `.ctb` files itself (see "Decrypting a .ctb file"). plungle's output has not yet been opened in the CPS.

Evidence levels used on this page: **fixture** (`fixtures/motorola_xpr7550/basic.ctb` and its decrypted `basic.ctb.xml`, an XPR 7550 UHF, model H56RDN9RA1AN, firmware R02.09.00.0001), **Motorola** (spec sheet, user guide, MOTOTRBO System Planner), **(inferred)** (a reading of the fixture that the CPS has not confirmed), and **(assumed)** (no source). Nothing on this page has been checked by opening a plungle-written file in the CPS.

Versions: CPS 16.0 build 828 (confirmed by the maintainer; the codeplug says `LTD_CODEPLUG VERSION="14.00.13"`). Other codeplug versions are read with a warning (P0008) and are not written. CPS 2.0 files (`.ctb2`, `.xctb`) are a different format and are not supported.

## What it supports

* Conventional analog (FM) and DMR channels: name, RX/TX frequency, receive only, power (High/Low as watts), TX timeout, TX admit criteria, bandwidth (12.5 / 20 / 25 kHz), CTCSS (TPL) and DCS (DPL) tones, timeslot, color code, TX contact, RX group list, scan list.
* Digital contacts (group, private, all call), RX group lists, scan lists, zones, and the radio ID with its alias.

## Not converted

* **Other channel types** (Capacity Plus, Linked Capacity Plus, Connect Plus, Capacity Max, and any personality type other than `ANLGCONV` / `DGTLCONV6PT25`): left out with a warning (P0008).
* **The Channel Pool**: the CPS keeps channels that are in no zone in a zone of type 0 called "Channel Pool". It is not read as a zone; its channels are channels in no zone. Writing puts every channel that is in no zone into it (up to its `ZP_LEQMAX`, 160).
* **Everything else in the codeplug** (radio-wide settings, buttons, menus, privacy keys, analog contacts, text messages, GPS, Wi-Fi, ...): not converted, but kept for writing back (see "Writing").
* **Squelch level**: `NORMAL` is the model's default squelch; `TIGHT` has no percentage and stays in the channel's kept settings (`CP_SQCHSET`). A squelch percentage from another radio is not written (C0006).
* **Scan skip flags**: MOTOTRBO channels have none (scan lists only); not written (C0006).

## Writing

plungle writes one file, `codeplug.ctb.xml`, which has to be encrypted back into a `.ctb` file (see "Decrypting a .ctb file") before CPS 16 can open it.

* **Into the radio's own codeplug.** Reading keeps the whole document except the records plungle converts (channels, contacts, RX group lists, scan lists, zones, the Channel Pool's members) in the codeplug's driver extras (`document`, and `channel pool position`). Each item keeps how its record differs from the record plungle would write for it: its `ListID` (contacts: `ListLetID`), its members' `ListLetIDs`, a channel's `type`, and every field that differs, as the CPS wrote it with `ListID="*"`. Writing puts the converted records back into that document with those differences, so a codeplug read and written again is byte-for-byte the same (tested on the fixture), and edits change only the records concerned.
* **From another radio's data.** Without a kept document, plungle uses its built-in sample (the fixture: an XPR 7550, UHF 403-512 MHz, with its serial number and radio settings) and reports that (C0007). To keep your radio's own settings, read its codeplug and merge the other codeplug into it (`plungle merge`).
* **New records** start from a record of the sample ("Power Low" for analog channels, "DMR S2 CC15" for digital ones, contact "LOCAL 9", the "Brandmeister", "Digital Scan" and "Digital Zone" lists), with the converted values written in.
* **Identifiers**: kept ones are reused when free; new records get the lowest free `ListID`. Member `ListLetID`s are unique across all lists of a kind (fixture); zone members use their channel's `ListID`, as in the fixture. Records plungle does not read (other channel types, unread lists) stay with their identifiers.
* **Greyed-out fields** (`Applicable`): plungle sets them as the CPS did in the fixture (inferred): an RX-only channel disables its TX fields (`CP_TOT`, `CP_TOTWRN`, `CP_TXFREQ`, `CP_TXINHXPLEN`, `CP_TXPWR`, `CP_TXREFFREQ`, `CP_TXSIGSYSIT*`, `CP_TXSQCHTY`, `CP_VOXSTATE`, `CP_TOTREKEYDELAY`); `CP_TOTREKEYDELAY` is disabled without a timeout; `CP_MTSTFCCTP1RSSITHRSHD_SUBS` is enabled only for "Channel Free"; the PL and DPL fields only for their tone type; `CP_UNMUTETYPE` with an RX tone; `CP_REVBURST` with a TX PL tone; `CP_TOCEN` with a TX DPL code; `CP_TALKAROUNDEN` and `CP_ARTSMODETYPE` (analog) when RX and TX differ. An all call disables `DU_CALLLSTID`, `DU_TXTMSGALTTNTP` and `DU_RINGTYPE`, and has `DU_ROUTETYPE` `NA`.
* **Derived values**: `CP_TXDEV` follows the bandwidth (`ID2PT5` 12.5 kHz, `ID4` 20 kHz, `ID5` 25 kHz; fixture), `CP_RXTPLCODE`/`CP_TXTPLCODE` hold Motorola's PL code (`STR_XZ` for 67.0 Hz, `STR_0Z` for 254.1 Hz in the fixture; the other 40 from Motorola's published table), `DU_CALLTYPEPART1` the call type (1 group, 2 private, 3 all call), `ZP_ZI` the zone's position (from 1, the Channel Pool included).
* **List links**: a `*_FTLLISHTYPE`/`*_NTLLISHTYPE` link to a member that is no longer written becomes `NULL`/0, which most lists in the fixture have.
* **Other references**: settings elsewhere that refer to a written kind of record (the One Touch Call buttons refer to contacts) and point at one that is gone are pointed at the first one written, with a warning (C0001).
* **Changes and checks**: channels outside the radio's band (`RS_BANDMINFREQ`/`RS_BANDMAXFREQ`, and 2-4) and AM channels are left out (C0004); a receive-only channel whose TX frequency is outside the band gets its RX frequency as TX (C0001). Power is High when the request reaches the band's high power, else Low (1 W), with C0001 when it differs; a channel without a power level gets Low (C0007). Timeouts are rounded down to 15-495 s in steps of 15 s (assumed from the CPS help). Admit criteria other than Always, Channel Free and (DMR) Color Code Free become Channel Free (C0001). CTCSS tones without a Motorola PL code (159.8, 165.5, 171.3, 177.3, 183.5, 189.9, 196.6, 199.5 Hz) are left out (C0001). An all call gets ID 16777215. A channel's own radio ID is not written (one radio ID per radio, C0006). The call alert of a contact without a kept ring style is not written (C0006): the CPS's spelling for an alert is not known. Names are cut to 16 characters; whether the CPS needs unique names is not known.
* **Safety net**: kept values that were edited by hand and are no longer one well-formed element are not used (C0006), and the whole output is parsed again before it is returned.

## Decrypting a .ctb file

The `.ctb` file is `<ARCHIVE TYPE="GEMSTONE">` with a base64 payload (encrypted with AES-CBC, gzip-compressed, signed; as described by the tools below, not checked here). The key is in the CPS installation. Two third-party, MIT-licensed tools do the work; they are kept outside plungle on purpose, and plungle neither ships nor runs them:

1. [george-hopkins/codeplug-prepare](https://github.com/george-hopkins/codeplug-prepare) (C#) reads the key from your own CPS installation (`cpservices.dll`) and writes `codeplug.cfg`.
2. [george-hopkins/codeplug](https://github.com/george-hopkins/codeplug) (Python, `codeplug` on PyPI) decrypts with that key: `codeplug decode file.ctb` writes the XML (`file.ctb.xml`). `codeplug build file.ctb.xml` encrypts and signs it back into a `.ctb` (for plungle's output: `codeplug build codeplug.ctb.xml`).

A report (codeplug issue #2, CPS 15.5) says a decoded and rebuilt file opened in the CPS; whether CPS 16 checks the signature is not known.

## Exporting from MOTOTRBO CPS 16

1. Read the radio (or open your codeplug) in CPS 16 and save it (*File > Save*), which writes a `.ctb` file.
2. Decrypt it (above).
3. Give plungle the decrypted XML file. Giving it the `.ctb` file gives an error that explains this.

## Importing into MOTOTRBO CPS 16

1. Encrypt `codeplug.ctb.xml` into a `.ctb` file (above).
2. Open it in CPS 16 and check the channels, zones and radio settings, especially when they came from plungle's sample.
3. Write it to the radio from the CPS.

## Reading the XML

* **Elements**: every value is an element with an `Applicable` attribute: `Enabled`, `Disabled` (greyed out in the CPS; the value is still there) or `NA` (not available on this radio). plungle reads values regardless of `Disabled`, and treats `NA` references as "none".
* **Identifiers**: channels and lists have a `ListID`, list members a `ListLetID`. These are identifiers, not positions (the fixture has channels 0-15 and 22). The order of records in the document is the CPS's order and is the model's order. A repeated identifier is skipped with an error (P0005).
* **Element order inside a record varies** between records of the same kind (fixture), so values are found by name.
* **References** are a triple, e.g. `<CP_UKPPERS TypeID="DIGITAL_UCL_DLL_TYPE" Alias="LOCAL 2">12</CP_UKPPERS>`, `<CP_UKPPERSTYPE>DIGITAL_UCL_DLL_TYPE</CP_UKPPERSTYPE>`, `<CP_UKPPERSID>12</CP_UKPPERSID>`. `NONE` means no reference. The `Alias` attribute is a stale display cache (in the fixture "RMH Wide" says `Alias="LOCAL 2"` but points at contact 0, "700 Wide"), so plungle reads only the `TYPE` and `ID` elements.
* **Lists** (`*_DLT_TYPE`) have a header (`*_DLH_TYPE`, with the name and `*_LEQMAX`, the most members allowed) and members (`*_DLL_TYPE`). The `*_FTLLISHID` / `*_NTLLISHID` fields look like a linked list but do not describe the member order in the fixture (only the first member has a "next"); plungle uses document order (inferred).
* **Text**: the decrypted fixture is ASCII; non-ASCII characters are numeric character references (`Fran&#231;ais`) and `>` is `&gt;`. A character reference to U+FFFF (reported in `VA_RESERVED` by codeplug issue #3) is not allowed in XML; plungle reads it as U+FFFD.

| Model | XML (in `APP_PARTITION`) | Notes |
|---|---|---|
| Channel | `CNV_PER_CMP_TYPE_GRP` / `CNV_PER_CMP_TYPE` (`ListID`) | about 250 elements each |
| name | `CP_CNVPERSALIAS` | 16 characters (assumed) |
| mode | `CP_PERSTYPE` | `ANLGCONV` FM, `DGTLCONV6PT25` DMR |
| RX / TX frequency | `CP_RXFREQ`, `CP_TXFREQ` | MHz, 6 decimals; an unreadable TX frequency makes the channel receive only |
| receive only | `CP_RXONLYEN` | `1`; TX elements become `Disabled` |
| power | `CP_TXPWR` | `HIGHPWR`, `LOWPWR`; read as 5 W (VHF, to 174 MHz), 4 W (UHF, to 527 MHz), 2.5 W (800/900 MHz), low 1 W (Motorola, XPR 7000e) |
| TX timeout | `CP_TOT` | seconds, `0` = off; written as 15-495 s in steps of 15 s (assumed) |
| TX permit | `CP_TXINHXPLEN` | `ALWAYS` always, `ONCHNNLFREE` channel free, `MTCHCLRCD` (DMR "Color Code Free": only traffic with the channel's own color code blocks TX, Motorola System Planner) different color code; analog "Correct PL" not seen yet. An unknown value reads as channel free (warning) |
| scan list | `CP_SCANPERSLISTIT` (analog), `CP_SCNROAMLISTIT` (digital, "Scan/Roam List") | type `SCAN_PER_DLH_TYPE` (inferred: no channel in the fixture has one; each field is `NA` on the other type). `CP_SCNROAMLISTIT` has no `TYPE`/`ID` elements: its `TypeID` attribute and text are the reference |
| bandwidth | `CP_CHNLBWDTH` | `STR_12PT5KHZ`, `STR_20KHZ`, `STR_25KHZ` |
| RX tone | `CP_XSQCHTY` (`CSQ`, `TPL`, `DPL`), `CP_RXTPLFREQ` (`67.0`), `CP_RXDPLCD` (octal, `23` = D023), `CP_RXDPLINV` (`1` inverted) | |
| TX tone | `CP_TXSQCHTY`, `CP_TXTTPLFREQ`, `CP_TXTDPLCD`, `CP_TXDPLINV` | note `TTPL`, `TDPL` |
| squelch | `CP_SQCHSET` | `NORMAL`, `TIGHT` |
| timeslot / color code | `CP_SLTASSGMNT` (`SLOT1`, `SLOT2`), `CP_COLORCODE` (0-15) | |
| TX contact | `CP_UKPPERS` → `DIGITAL_UCL_DLL_TYPE` | |
| RX group list | `CP_TGLISTIT` → `RX_TG_LIST_DLH_TYPE` | value = the list's `ListID` |
| Talkgroup | `DIGITAL_UCL_DLH_TYPE_GRP` / `DIGITAL_UCL_DLT_TYPE` / `DIGITAL_UCL_DLL_TYPE` (`ListLetID`) | `DU_CALLALIAS`, `DU_CALLLSTID`, `DU_CALLTYPE` (`GRPCALL`, `PRIVCALL`, `DGTLALLSYSCALL`); `DU_RINGTYPE` other than `NOSTYLE` is an alert (inferred) |
| Talkgroup list | `RX_TG_LIST_DLT_TYPE` (`ListID`) | name `RXTG_RXTGLISTALIAS`; members `RXTG_DGUCLCOMP` → contact |
| Scan list | `SCAN_PER_DLT_TYPE` (`ListID`) | name `SP_SCANLISTALIAS`; members `SP_CNVPERCOMP` → channel |
| Zone | `ZN_PER_ASGN_DLT_TYPE` | name `ZP_ZONEALIAS`; `ZP_ZONETYPE` 1 zone, 0 Channel Pool; members `ZP_PERSIT` → channel |
| Radio ID | `RAD_CFG_CMP_TYPE` | `RC_SUBSCRIBERID`, name `RC_RADIOALIAS` |

## Limits

| Limit | Value | Source |
|---|---|---|
| Channels | 1000 | Motorola (XPR 7550e; 32 on the 7350e) |
| Zones / channels per zone | 250 / 160 | Motorola user guide; `ZP_LEQMAX` 160 (fixture) |
| Scan lists / members | 250 / 15 | Motorola user guide (250, 16 members); `SP_LEQMAX` 15 (fixture) |
| Contacts | 1000 | `DU_LEQMAX` (fixture) |
| RX group lists / members | ?? / 16 | `RXTG_LEQMAX` (fixture) |
| Names | 16 | assumed (Motorola documents 16 for the radio alias only) |
| Radio IDs | 1 (1-16776415) | Motorola System Planner |
| Frequencies | VHF 136-174, UHF 403-527, 800 MHz 806-825/851-870, 900 MHz 896-902/935-941 | Motorola spec sheet; per radio, so none are declared; writing checks the codeplug's own band (`RS_BANDMINFREQ`/`RS_BANDMAXFREQ`: 403-512 MHz in the fixture) |

## Verified vs inferred

* Fixture: everything in the table above except where marked inferred.
* Writing: tested by reading and writing the fixture (byte-for-byte), edits of it, and conversions from other drivers, read back by this driver. Not yet opened in the CPS or written to a radio.
* Not seen in any file: a channel with a scan list, an alert on a contact, the analog "Correct PL" admit value, other personality types, codeplug versions other than 14.00.13.
* Not known: TOT range, name lengths and uniqueness, the number of RX group lists, whether a channel can be in two zones, whether the CPS recomputes `Applicable` and the derived values itself, whether CPS 16 accepts a rebuilt `.ctb`, and the decrypt tool's output line endings (the fixture is LF in git, which normalized it when it was committed).
