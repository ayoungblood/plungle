# Selecting items

A **selection** says which items of one kind (channels, zones, scan lists, talkgroups, talkgroup lists, or radio IDs) you mean, by criteria instead of by hand. The editor's "Select matching" builds one with a form; the command line reads one from a JSON file (`--select`). This page describes the JSON.

```json
{
  "kind": "channel",
  "match": {
    "all": [
      { "field": { "field": "mode", "op": "is", "value": "dmr" } },
      { "band": "Amateur 70cm" },
      { "not": { "member_of": { "kind": "zone", "id": "local" } } }
    ]
  }
}
```

That selects the DMR channels whose receive frequency is in the 70 cm band and that are not in the zone with the id `local`. Keeping a selection (the command line) removes every other item of that kind, and every reference to the removed items; each broken reference is reported.

A selection with a problem (an unknown field, a value that does not parse, ...) selects nothing and every problem is reported with a `Q` code (see [Diagnostics](diagnostics.md)).

## The selection

| Key | Meaning |
|---|---|
| `kind` | `channel`, `zone`, `scan_list`, `talkgroup`, `talkgroup_list`, or `radio_id` |
| `match` | one criterion (below); use `all` to combine several |

Unknown keys are rejected, so a misspelled key is noticed.

## Criteria

Each criterion is an object with one key.

| Criterion | Meaning |
|---|---|
| `{"all": [c, ...]}` | every criterion matches (an empty list matches everything) |
| `{"any": [c, ...]}` | at least one matches (an empty list matches nothing) |
| `{"not": c}` | the criterion does not match |
| `{"field": {"field": "name", "op": "is", "value": "x"}}` | a test on one field (below) |
| `{"position": {"from": 1, "to": 16}}` | the item's position in the codeplug's list, counting from 1, both ends included |
| `{"band": "Amateur 70cm"}` | channels whose receive frequency is in the bandplan band with this name (ignoring case); the names are in your [bandplan](bandplan.md) |
| `{"member_of": {"kind": "zone", "id": "local"}}` | channels in the zone or scan list with that id, or talkgroups in the talkgroup list; without `id`, in any list of that kind |

`position` counts places in the whole list, whatever else the selection tests. `band` only applies to channels, and `member_of` only to channels (`zone`, `scan_list`) and talkgroups (`talkgroup_list`).

## Field tests

A field test has a `field` (a key from the lists below), an `op`, and, depending on the operator, a `value` and a `value2`. Values are written as you would type them into the editor and are compared as what they mean: `146.52`, `146.520` and `146.52 MHz` are the same frequency, `100` and `100.0` the same tone, `0.5` and `500 mW` the same power.

| Operator | Meaning |
|---|---|
| `is`, `is_not` | equal, not equal (text ignores case) |
| `contains` | the text shown in the editor contains the value, ignoring case |
| `matches` | the text shown in the editor matches the value as a whole, ignoring case: `*` stands for any text (including none) and `?` for one character; there is no way to match a literal `*` or `?` |
| `less`, `greater` | smaller, larger (numbers only) |
| `between` | `value` up to `value2`, both included (numbers only) |
| `empty`, `not_empty` | nothing in the field |

Operators by field type:

| Field type | Operators |
|---|---|
| text (names), tones, choices, references, `zones` | `is`, `is_not`, `contains`, `matches`, `empty`, `not_empty` |
| numbers: frequencies, offset, power, timeout, squelch, plain numbers, counts | `is`, `is_not`, `less`, `greater`, `between`, `empty`, `not_empty` |
| yes/no | `is`, `is_not`, `empty`, `not_empty` |

Notes:

* **References** (`talkgroup`, `scan_list`, ...): `is` takes the item's id or, if only one item has it, its name; `contains` and `matches` test the referenced item's name. `empty` means no reference.
* **Tones**: `is` compares the tone, so `100` matches CTCSS 100.0 Hz; `is` with `none` matches channels with no tone. `contains` and `matches` test the text (`100.0`, `D023N`).
* **Power, timeout, squelch**: `default` and `off` are not numbers, so they never match `less`, `greater`, or `between`; test them with `is`.
* **Fields that do not apply** to a channel's mode (a color code on an FM channel, a tone on a DMR channel) count as empty: `empty` matches, `is_not` matches (it is the opposite of `is`), and every other test does not. To avoid FM channels in a color code test, also test the mode.
* A bad value, such as a frequency that is not a number, is an error, not "no match".

## Fields

Keys are the same as in the editor. `zones`, `members`, and `used_by` are calculated.

**Channels:** `name` (text), `mode` (`fm`, `am`, `dmr`), `rx_frequency`, `tx_frequency` (MHz), `offset` (TX minus RX in MHz, e.g. `+0.6`, `0` for simplex), `power` (watts, `500 mW`, or `default`), `bandwidth` (`12.5`, `20`, `25`; FM only), `squelch` (`default` or 0-100; FM and AM), `rx_tone`, `tx_tone` (tone; FM only), `timeslot` (`1`, `2`; DMR only), `color_code` (0-15; DMR only), `talkgroup`, `talkgroup_list`, `radio_id` (references; DMR only), `rx_only` (yes/no), `tx_permit` (`always`, `channel_free`, `different_tone`, `same_color_code`, `different_color_code`), `tx_timeout` (`default`, `off`, or seconds), `scan_list` (reference), `skip_zone`, `skip_all` (yes/no), `zones` (the names of the zones containing the channel, text).

**Zones:** `name` (text), `members` (number of channels).

**Scan lists, talkgroup lists:** `name` (text), `members` (number of members), `used_by` (number of channels using the list).

**Talkgroups:** `name` (text), `number` (1-16777215), `call_type` (`group`, `private`, `all_call`), `alert` (yes/no), `used_by` (number of channels and lists using it).

**Radio IDs:** `name` (text), `number` (1-16777215).

## Examples

DMR channels in 70 cm that are not in the zone `local` (the selection at the top).

Channels whose name starts with `W0`:

```json
{ "kind": "channel",
  "match": { "field": { "field": "name", "op": "matches", "value": "W0*" } } }
```

The first sixteen channels:

```json
{ "kind": "channel", "match": { "position": { "from": 1, "to": 16 } } }
```

FM channels with a 100.0 Hz receive tone between 146 and 148 MHz:

```json
{ "kind": "channel",
  "match": { "all": [
    { "field": { "field": "mode", "op": "is", "value": "fm" } },
    { "field": { "field": "rx_tone", "op": "is", "value": "100.0" } },
    { "field": { "field": "rx_frequency", "op": "between", "value": "146", "value2": "148" } } ] } }
```

Channels that are in no zone:

```json
{ "kind": "channel", "match": { "not": { "member_of": { "kind": "zone" } } } }
```

Private-call talkgroups, or those with numbers above 3000:

```json
{ "kind": "talkgroup",
  "match": { "any": [
    { "field": { "field": "call_type", "op": "is", "value": "private" } },
    { "field": { "field": "number", "op": "greater", "value": "3000" } } ] } }
```

The legacy `c:1-5 auto` filter (the first five channels and only the scan lists and talkgroup lists they use) is three selections, kept one after another: the channels, then the scan lists, then the talkgroup lists, each with the `used_by` test.

```json
{ "kind": "channel", "match": { "position": { "from": 1, "to": 5 } } }
{ "kind": "scan_list",
  "match": { "field": { "field": "used_by", "op": "greater", "value": "0" } } }
{ "kind": "talkgroup_list",
  "match": { "field": { "field": "used_by", "op": "greater", "value": "0" } } }
```
