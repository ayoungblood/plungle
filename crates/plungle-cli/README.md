# plungle CLI

`plungle` converts radio codeplugs between the files a CPS (customer programming software)
exports/imports and plungle's shared JSON format. It does not read or program radios.

## CLI

```sh
plungle models                                    # list formats and what each can do
plungle parse auto ~/Export out.json              # CPS export -> plungle JSON (detects the format)
plungle parse opengd77_rt3s export.zip > cp.json  # JSON on stdout; messages stay on stderr
plungle generate anytone_x78 cp.json out.zip      # plungle JSON -> CPS import package (zip)
plungle generate chirp_generic cp.json out/       # ... or a folder (created if needed)
plungle convert auto anytone_x78 ~/Export out/    # CPS -> CPS in one step
plungle validate --target opengd77_rt3s cp.json   # check a codeplug against a radio's limits
plungle merge a.json ~/Export b.zip -o all.json   # combine codeplugs (formats detected per input)
plungle merge a.json b.json --on-conflict keep-both > all.json
plungle parse auto ~/Export cp.json --select dmr.json   # keep only what a selection matches
```

`merge` reads each input (a folder, file, or zip; plungle JSON or a CPS export; `--from <format>`
overrides the detection for all of them), merges them in order, checks the result, and writes
plungle JSON to stdout or `-o <file>`. Problems found while reading an input name that input.
`--on-conflict` decides what happens when a later input has an item (channel, zone, talkgroup, ...)
with the same name as an existing one: `keep-existing` (default: the first wins), `keep-both` (the
later one is renamed "Name 2"), `replace` (the later one's content replaces the first), or
`combine` (zones, scan lists, and talkgroup lists get one list with all the members; other items
keep the existing one). Identical items are merged silently. One input is allowed: it is read,
checked, and rewritten (handy with `--select`).

`--select <file.json>` (on `parse`, `generate`, `convert`, and `merge`, where it applies to the
merged result) keeps only the items of one kind that a selection matches and removes every
reference to the others, reporting each one. It can be repeated; the selections apply in the order
given. The selection format is described in [docs/selection.md](../../docs/selection.md). A
selection file that cannot be read or is not valid JSON of that shape stops the command (exit status
1, like a bad `--bandplan`); a selection that is valid JSON but names an unknown field or a bad
value is reported with `Q` codes and nothing is written.

Inputs can be a folder (read recursively; hidden files are skipped), a single file, or a `.zip`.
Outputs ending in `.zip` are zipped (with a README of import instructions); anything else is a
folder. A single-file result goes to the output path itself if it has an extension
(`out.json`), otherwise into that folder. The CLI refuses to overwrite an existing output file
or zip, or to write into a folder that already has files in it, unless you add `--force`
(`parse`, `generate`, `convert`, `merge`; existing files with the same names are replaced, others are
left alone).

Options (work before or after the subcommand):

| Option | Meaning |
| --- | --- |
| `--bandplan <file>` | use your own bandplan instead of the built-in US one |
| `--encoding <label>` | force the text encoding of all input files (`utf-8`, `windows-1252`, ...) |
| `--diagnostics human\|json` | readable text (default) or one JSON document |
| `--deny-warnings` | exit with status 1 if there are warnings |
| `-q`, `--quiet` | show only errors |
| `-v`, `-vv`, `-vvv` | show info messages and every repeat; more developer logging |
| `--color auto\|always\|never` | colors (`auto` honors `NO_COLOR` and only colors terminals) |

### Output streams

* stdout carries only data: the codeplug from `parse` without an output file, the `models` list,
  or, with `--diagnostics json`, the JSON report. If the codeplug itself goes to stdout, the JSON
  report goes to stderr instead so the two never mix.
* stderr carries everything meant for a person: diagnostics, the summary line, developer logs.
* The JSON report has `success`, `exit_code`, `summary`, `error`, `detected_format`, `counts`, and
  the list of `diagnostics` (each with `code`, `severity`, `message`, `location`, `help`,
  `change`). `-q` limits the list to errors.

### Exit codes

| Code | Meaning |
| --- | --- |
| 0 | success |
| 1 | finished with errors (or warnings with `--deny-warnings`), or a fatal problem such as a missing input file |
| 2 | usage error (unknown option, bad `--encoding`, missing argument) |
| 70 | internal error: a bug in plungle; please report it |

If a conversion has errors, the output is still written (so you can inspect it) and the summary
says so. If nothing could be produced, nothing is written.

### Example

```text
$ plungle convert auto anytone_x78 ~/Export out/
plungle: detected format opengd77_rt3s (OpenGD77 CPS)
warning[P0004] Channels.csv:12 [Power]: power "9000" is not a known level (9000 → default)
  help: Use one of the power levels your CPS lists.
plungle: 0 errors, 1 warning — read 18 channels, 3 zones; wrote the anytone_x78 package to out/
```

Diagnostic codes are documented in [docs/diagnostics.md](../../docs/diagnostics.md).
