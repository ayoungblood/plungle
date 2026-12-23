# [docs](index.md)/radios

For an overview of current support, see the [README](../README.md). For model-specific information, see the list below:

* [ailunce_hd1](radios/ailunce_hd1.md)
* [alinco_djmd5t](radios/alinco_djmd5t.md)
* [anytone_x78](radios/anytone_x78.md)
* [anytone_rdt](radios/anytone_rdt.md) (`anytone_d878uv_rdt`, `anytone_d878uvii_rdt`, `anytone_d578uv_rdt`, `anytone_d868uv_rdt`, `anytone_d168uv_rdt`)
* [chirp_generic](radios/chirp_generic.md)
* [mototrbo_cps16](radios/mototrbo_cps16.md)
* [opengd77_rt3s](radios/opengd77_rt3s.md)
* [radiofoundry](radios/radiofoundry.md)
* [qdmr](radios/qdmr.md)
* [tyt_mduv390](radios/tyt_mduv390.md)

## Properties

@TODO move out

### Ailunce HD1

Based on V3.03 CPS (CSV export; see [ailunce_hd1](radios/ailunce_hd1.md))

* TX Frequencies: none declared (fixture 145 - 462 MHz; radio coverage not sourced)
* Supported modes: FM, DMR
* Max channels: 3000 (inferred from the export's padded rows)
* Max channel name length: 14 (assumed)
* Zones, scan lists, radio IDs: not in the CSV export
* Max talkgroups: no limit declared
* Max talkgroup name length: 14 (assumed)
* Talkgroup lists: per channel, no count limit
* Max talkgroups per talkgroup list: 33

### Anytone AT-D878UVII

* TX Frequencies: 136 - 174 MHz, 400 - 480 MHz
* CTCSS: 62.5 - 254.1 + custom (50 - 260)
* Supported modes: FM, NFM, DMR
* Max channels: 4000
* Max channel name length: 16
* Max zones: 250
* Max zone name length: 16
* Max channels per zone: 250
* Max scanlists: ??
* Max scanlist name length: 16
* Max channels per scanlist: ??
* Max talkgroups: 10000
* Max talkgroup name length: 16
* Max talkgroup lists: ??
* Max talkgroups per talkgroup list: ??

### Retevis RT3S

### Retevis RT3S (OpenGD77)

* TX Frequencies: 144 - 148 MHz, 420 - 450 MHz
* Supported modes: FM, NFM, DMR
* Max channels: 1024
* Max channel name length: 16
* Max zones: 68
* Max zone name length: 16
* Max channels per zone: 80
* Max talkgroups: 1024
* Max talkgroup name length: ??
* Max talkgroup lists: 76
* Max talkgroups per talkgroup list: 32
