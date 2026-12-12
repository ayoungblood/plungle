# plungle JSON (shared codeplug format)

plungle converts every CPS export into one device-agnostic model and can save it as JSON. You can keep a codeplug in this format, edit it by hand, and generate packages for any supported radio from it. The authoritative definition is `crates/plungle-core/src/model.rs`.

* UTF-8, no BOM. Pretty-printed by plungle; any valid JSON is accepted.
* `plungle_format` is the schema version (currently `1`). plungle upgrades older files on read and refuses files from a newer plungle.
* Items reference each other by `id`, never by name, so names can repeat, change, or be shortened for a radio without breaking zones and lists. Ids are generated from names on import (`"Local 2m"` → `"local-2m"`, then `"local-2m-2"`) and must be unique within their kind. You may change them; update the references too.
* The order of items in each list is the order they appear in the radio.
* Optional fields may be omitted; defaults are listed below.

## Example

```json
{
  "plungle_format": 1,
  "source": "opengd77_rt3s",
  "channels": [
    {
      "id": "local-2m",
      "name": "Local 2m",
      "rx_frequency": 146940000,
      "tx_frequency": 146340000,
      "power": { "milliwatts": 5000 },
      "tx_timeout": { "seconds": 180 },
      "mode": "fm",
      "bandwidth": 25000,
      "tx_tone": { "ctcss": 100.0 }
    },
    {
      "id": "bm-tac-310",
      "name": "BM TAC 310",
      "rx_frequency": 446075000,
      "tx_frequency": 441075000,
      "mode": "dmr",
      "timeslot": 2,
      "color_code": 1,
      "talkgroup": "tac-310"
    }
  ],
  "zones": [{ "id": "home", "name": "Home", "channels": ["local-2m", "bm-tac-310"] }],
  "talkgroups": [{ "id": "tac-310", "name": "TAC 310", "number": 310, "call_type": "group" }]
}
```

## Codeplug

| Field | Type | Notes |
|---|---|---|
| `plungle_format` | integer | Required. Schema version. |
| `source` | string | Driver the codeplug was imported from. |
| `channels`, `zones`, `scan_lists`, `talkgroups`, `talkgroup_lists`, `radio_ids` | arrays | Default empty. |
| `extras` | object | Driver-specific settings (see Extras). |

## Channel

| Field | Type | Default | Notes |
|---|---|---|---|
| `id`, `name` | string | | |
| `rx_frequency`, `tx_frequency` | integer (Hz) | | Exact; `146520000` is 146.52 MHz. Keep `tx_frequency` even for RX-only channels. |
| `rx_only` | bool | `false` | |
| `power` | `"default"` or `{"milliwatts": n}` | `"default"` | Nominal output power; drivers map it to the radio's nearest level that does not exceed it. |
| `tx_timeout` | `"default"`, `"off"`, or `{"seconds": n}` | `"default"` | |
| `tx_permit` | `"always"`, `"channel_free"`, `"different_tone"`, `"same_color_code"`, `"different_color_code"` | `"always"` | |
| `scan` | `{"skip_zone": bool, "skip_all": bool, "scan_list": id}` | all off | |
| `mode` | `"fm"`, `"am"`, `"dmr"` | | Selects which of the fields below apply. |
| `provenance` | `{"driver", "file", "line"}` | | Where the channel was read from (informational). |
| `extras` | object | | See Extras. |

FM (`"mode": "fm"`): `bandwidth` (Hz, `12500` narrow / `25000` wide), `squelch` (`"default"` or `{"percent": 0-100}`), `rx_tone` and `tx_tone` (`{"ctcss": 88.5}` in Hz with one decimal, or `{"dcs": "D023N"}` / `"D023I"`; omit for none).

AM (`"mode": "am"`): `squelch`.

DMR (`"mode": "dmr"`): `timeslot` (1 or 2), `color_code` (0-15), `talkgroup` (talkgroup id transmitted to), `talkgroup_list` (receive group list id), `radio_id` (radio ID id; omit for the radio's default).

## Zone and scan list

`id`, `name`, `channels` (array of channel ids).

## Talkgroup

`id`, `name`, `number` (1-16777215), `call_type` (`"group"` default, `"private"`, `"all_call"`), `alert` (bool, ring on incoming calls).

## Talkgroup list

`id`, `name`, `talkgroups` (array of talkgroup ids). Called "RX group list" or "TG list" in most CPSs.

## Radio ID

`id`, `name`, `number` (your DMR ID).

## Extras

`extras` holds data plungle doesn't model yet, keyed by driver and then by the CPS's own field (usually the column name), e.g. `{"opengd77_rt3s": {"VOX": "Off"}}`. Generating for the same driver writes it back unchanged; other drivers ignore it.
