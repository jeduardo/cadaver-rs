# CLI interface inventory (Task 6, partial)

Entries map to cases in `tests/contract/cases.py`. Task 6 coverage remains
incomplete; see the local Task 6 report.

## Startup

| Interface | Case IDs |
|---|---|
| `-h`, `--help` | `help-short`, `help-long` |
| `-V`, `--version` | `version-short`, `version-long` |
| `-t`, `--tolerant` | `tolerant-flag`, `tolerant-long` |
| `-r`, `--rcfile` | `rcfile-flag`, `rcfile-controlled` |
| `-p`, `--proxy` | `proxy-flag`, `proxy-long` |
| Invalid `-e` and option | `invalid-e`, `invalid-flag` |
| Missing and extra URL | `no-url`, `missing-url` |
| Missing HOME and unreadable rc | `missing-home`, `unreadable-rc` |

## Commands and aliases

| Interface | Case IDs |
|---|---|
| `help`, `h`, `?`, `about`; disconnected `open` and `close` | `commands-aliases` |
| Authenticated `open`, `pwd`, and `close` | `open-close-success` |
| `quit`, `exit`, `bye` | `commands-aliases`, `quit-aliases`, `bye-alias` |
| `set`, `unset`, `describe`, `echo` | `set-options`, `invalid-options` |
| `lpwd`, `lcd`, `lls` | `local-commands` |
| Unknown command; argument errors | `unknown-command`, `argument-errors` |
| `ls`, `cd`, `pwd`, `mkdir`, `rmcol`, `cp`, `mv`, `rename`, `rm` | `resource-commands` |
| Missing remote listing | `resource-missing` |
| `get`, `put`, `mget`, `mput` | `get-put-transfer` (capture only; outcome assertion pending) |
| Missing transfer sources | `transfer-missing` |

## Runtime options and profiles

`set-options` covers `tolerant`, `overwrite`, `expect100`, `utf8`, `quiet`,
`searchall`, `keepalive`, `lockowner`, `lockstore`, `editor`, `client-cert`,
`client-cert-uri`, `namespace`, `pager`, `proxy`, `proxy-port`, `systemproxy`,
`searchorder`, `searchdorder`, `debug`, `lockscope`, `lockdepth`, and
`searchdepth`. `invalid-options` covers invalid values and unknown options.

`readline-prompt`, `eof`, and `input-echo` run with both build profiles.

Not yet covered: `resumeget`, `cat`, `less`/`more`, `head`, `edit`, complete
local-file error checks, multiple-file byte/state checks, and representative
server error outcomes. The checked-in fake pager/editor helpers have not yet
been integrated into cases. Task 6 completion is not claimed.
