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
```

Inputs can be a folder (read recursively; hidden files are skipped), a single file, or a `.zip`.
Outputs ending in `.zip` are zipped (with a README of import instructions); anything else is a
folder. A single-file result goes to the output path itself if it has an extension
(`out.json`), otherwise into that folder. The CLI refuses to overwrite an existing output file
or zip, or to write into a folder that already has files in it, unless you add `--force`
(`parse`, `generate`, `convert`; existing files with the same names are replaced, others are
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
