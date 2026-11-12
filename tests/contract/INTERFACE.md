# CLI interface inventory (Task 6)

Entries map to cases in `tests/contract/cases.py`. The local Task 6 report
tracks validation and review status.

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
| `get`, `resumeget`, `put`, `mget`, `mput` | `get-put-transfer` (downloaded and uploaded bytes asserted) |
| `cat`, `head`, `less`, `more` | `content-commands` |
| `edit` | `content-commands` (edited server bytes asserted) |
| Missing local upload sources | `transfer-missing` |
| Failed local download destinations | `transfer-missing` |
| Remote GET 404 | `transfer-missing`, `server-errors` |
| WebDAV 405 and 409 errors | `server-errors` |

## Runtime options and profiles

`set-options` covers `tolerant`, `overwrite`, `expect100`, `utf8`, `quiet`,
`searchall`, `keepalive`, `lockowner`, `lockstore`, `editor`, `client-cert`,
`client-cert-uri`, `namespace`, `pager`, `proxy`, `proxy-port`, `systemproxy`,
`searchorder`, `searchdorder`, `debug`, `lockscope`, `lockdepth`, and
`searchdepth`. `invalid-options` covers invalid values and unknown options.

`readline-prompt`, `eof`, and `input-echo` run with both build profiles.

Transfer progress frames are removed before fixture comparison because the C
client emits them at timing-dependent intervals. Other terminal output and
local and remote bytes remain checked.

The `transfer-missing` and `server-errors` cases assert local-file and remote
resource outcomes in addition to their terminal fixtures.
