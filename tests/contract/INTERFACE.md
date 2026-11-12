# CLI interface inventory (Task 5)

Entries map to cases in `tests/contract/cases.py`. Task 6/7 WebDAV behavior
beyond basic open and close remains pending.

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

`rcfile-controlled` loads `set tolerant` from a test rc file. The captured
option list confirms `tolerant: on`. `unreadable-rc` passes the existing HOME
directory as the rc path. The C client exits 0 and prints no rc read error for
that path.

## Commands and aliases

| Interface | Case IDs |
|---|---|
| `help`, `h`, `?`, `about` | `commands-aliases` |
| Disconnected `open` and `close` | `commands-aliases` |
| Successful authenticated `open`, `pwd`, and `close` | `open-close-success` |
| `quit` | `commands-aliases` |
| `exit` | `quit-aliases` |
| `bye` | `bye-alias` |
| `set`, `unset`, `describe`, and `echo` | `set-options`, `invalid-options` |
| `lpwd`, `lcd`, and `lls` | `local-commands` |
| Unknown command | `unknown-command` |
| Argument-count errors | `argument-errors` |

The successful open case uses a server that requires credentials from the
controlled `.netrc` file. Its transcript confirms the connection with `pwd`
and then closes it.

## Runtime options

`set-options` covers `tolerant`, `overwrite`, `expect100`, `utf8`, `quiet`,
`searchall`, `keepalive`, `lockowner`, `lockstore`, `editor`, `client-cert`,
`client-cert-uri`, `namespace`, `pager`, `proxy`, `proxy-port`, `systemproxy`,
`searchorder`, `searchdorder`, `debug`, `lockscope`, `lockdepth`, and
`searchdepth`. Boolean options use the supported `set name` or `unset name`
syntax. `invalid-options` covers invalid values for `lockscope`, `lockdepth`,
`debug`, and `tolerant`, plus an unknown option. `searchdepth 2` falls back to
`infinity`, which the captured option list confirms.

## Interactive profiles

`readline-prompt`, `eof`, and `input-echo` run with both build profiles. The
EOF case sends Ctrl-D after the prompt appears. Profile-specific fixtures are
used when output bytes differ.
