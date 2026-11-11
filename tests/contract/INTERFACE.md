# CLI interface inventory (Task 5)

Startup cases in `cases.py`: `-h`/`--help` (help-short/help-long), `-V`/`--version` (version-short/version-long), `-t`/`--tolerant` (tolerant-flag/tolerant-long), `-r`/`--rcfile` (rcfile-flag), `-p`/`--proxy` (proxy-flag), invalid `-e` (invalid-e), invalid flag (invalid-flag), extra URL (missing-url), and no URL (no-url). Missing HOME and unreadable rcfile remain pending because the current runner forcibly creates HOME and does not provision home files.

Commands/aliases: `help`, `h`, `?` — commands-aliases; `about` — commands-aliases; `open` and `close` — commands-aliases (no server URL currently supplied, so successful connection flow pending); `quit` — commands-aliases; `exit` — quit-aliases; `bye` — bye-alias. `set`, `unset`, `describe`, `echo` — set-options and invalid-options. `lpwd`, `lcd`, `lls` — local-commands. Unknown command — unknown-command. Arity errors — argument-errors. Disconnected operation coverage is pending.

Runtime options (set-options): tolerant, overwrite, expect100, utf8, quiet, searchall, keepalive, lockowner, lockstore, editor, client-cert, client-cert-uri, namespace, pager, proxy, proxy-port, systemproxy, searchorder, searchdorder, debug, lockscope, lockdepth, searchdepth. Handled invalid values are attempted in invalid-options.

Interactive cases include readline prompt and echoed input (`readline-prompt`, `input-echo`); no-readline counterparts are captured in the profile fixtures. Pipe EOF is `eof`; PTY EOF remains pending because the harness currently does not close PTY input after sending bytes. Task 6/7 server command cases are explicitly pending.
