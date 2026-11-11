# CLI interface inventory (Task 5)

All entries below are registered in `tests/contract/cases.py`; Task 6/7 WebDAV-specific behavior remains pending.

## Startup

| Interface | Case IDs |
|---|---|
| `-h`, `--help` | help-short, help-long |
| `-V`, `--version` | version-short, version-long |
| `-t`, `--tolerant` | tolerant-flag, tolerant-long |
| `-r`, `--rcfile`; controlled rc | rcfile-flag, rcfile-controlled |
| `-p`, `--proxy` | proxy-flag |
| invalid `-e`, invalid option | invalid-e, invalid-flag |
| missing URL, extra URL | no-url, missing-url |
| missing HOME, unreadable rc | missing-home, unreadable-rc |

## Commands, aliases, and interactive behavior

`help`, `h`, `?`, `about`, `open`, `close`, `quit`: commands-aliases; successful authenticated `open` then `close`: open-close-success. `exit`: quit-aliases. `bye`: bye-alias. `set`, `unset`, `describe`, `echo`: set-options and invalid-options. `lpwd`, `lcd`, `lls`: local-commands. Unknown command: unknown-command. Argument-count errors: argument-errors. EOF: eof. Readline prompt and echo: readline-prompt, input-echo; the same cases run for both readline and no-readline profiles.

## Runtime options

`set-options` exercises every listed option: `tolerant`, `overwrite`, `expect100`, `utf8`, `quiet`, `searchall`, `keepalive`, `lockowner`, `lockstore`, `editor`, `client-cert`, `client-cert-uri`, `namespace`, `pager`, `proxy`, `proxy-port`, `systemproxy`, `searchorder`, `searchdorder`, `debug`, `lockscope`, `lockdepth`, `searchdepth`. `invalid-options` exercises handled invalid values for `lockscope`, `lockdepth`, `searchdepth`, `debug`, unknown option, and `tolerant`.

Server-backed behavior beyond basic open/close is Task 6/7 and intentionally pending.
