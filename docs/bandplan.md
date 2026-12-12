# Bandplan file

plungle checks every channel against a bandplan: which band its frequencies are in, whether the repeater offset is usual for that band, and whether it transmits outside the amateur bands. The built-in plan covers the United States (amateur bands per 47 CFR §97.301, MURS, FRS/GMRS, and common receive-only services). You can replace it with your own file: in the web page under **Settings → Bandplan**, or with `plungle --bandplan <file>`. Download the built-in plan from the web page as a starting point.

A bandplan with errors is rejected and the previous one stays in use; warnings (such as overlapping bands) are shown but the plan is used.

## Format (version 1)

```json
{
  "plungle_bandplan": 1,
  "name": "United States",
  "description": "Optional text",
  "source": "Optional: where the data comes from",
  "bands": [
    {
      "name": "Amateur 2m",
      "service": "amateur",
      "ranges": [{ "low_mhz": "144.000", "high_mhz": "148.000" }],
      "repeater_offsets_mhz": ["0.600"],
      "source": "47 CFR 97.301(a)"
    }
  ]
}
```

| Field | Notes |
|---|---|
| `plungle_bandplan` | Schema version. Required. |
| `name` | Shown with validation results. Required. |
| `description`, `source` | Optional text. |
| `bands[].name` | Required. |
| `bands[].service` | `amateur`, `murs`, `frs`, `gmrs`, or `other` (receive-only for most users). Decides which transmit warnings apply. |
| `bands[].ranges` | One or more inclusive ranges in MHz as strings (exact to 1 Hz). `low_mhz` equal to `high_mhz` is a single frequency (e.g. a MURS channel). |
| `bands[].repeater_offsets_mhz` | Usual repeater offsets (absolute values). Omit to skip the offset check. |
| `bands[].source` | Optional: regulation section or URL. |

Unknown fields are rejected, so typos are caught. Frequencies are strings (`"146.520"`) rather than numbers so they are exact.
