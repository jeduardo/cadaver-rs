# CLI interface inventory

Entries map to cases in `tests/contract/cases.py`.

## Startup

| Interface | Case IDs |
|---|---|
| `-h`, `--help` | `help-short`, `help-long` |
| `-V`, `--version` | `version-short`, `version-long` |
| `-t`, `--tolerant` | `tolerant-flag`, `tolerant-long` |
| `-r`, `--rcfile` | `rcfile-flag`, `rcfile-controlled` |
| `-p`, `--proxy` | `proxy-flag`, `proxy-long`, `proxy-port-cli` |
| Invalid `-e` and option | `invalid-e`, `invalid-flag` |
| Missing and extra URL | `no-url`, `missing-url`, `command-line-url` |
| Signal termination | `signal-interrupt`, `signal-connected` |
| Empty command line | `blank-command` |
| Missing HOME and unreadable rc | `missing-home`, `unreadable-rc` |
| Missing rcfile | `missing-rcfile` |
| Quit command in rcfile | `rcfile-quit` |

## Commands and aliases

| Interface | Case IDs |
|---|---|
| `help`, `h`, `?`, `about` | `commands-aliases` |
| Disconnected `open`, `close` | `commands-aliases` |
| Invalid and unsupported `open` URLs | `commands-aliases` |
| Opening a missing collection | `open-missing-collection` |
| Tolerated non-WebDAV collection | `open-non-webdav` |
| Connection status messages | `open-status` |
| Failed OPTIONS request | `open-options-error` |
| Invalid native filename byte | `invalid-native-character` |
| Connection refused | `open-connection-refused` |
| Proxy and DNS failures | `open-proxy-refused`, `open-dns-failure` |
| Missing client certificate | `client-cert-invalid` |
| TLS certificate warnings and acceptance | `tls-cert-mismatch`, |
|  | `tls-cert-no-identity` |
| TLS certificate rejection | `tls-cert-reject` |
| Encrypted client certificate prompts | `client-cert-encrypted`, |
|  | `client-cert-uri-encrypted` |
| Authenticated `open`, `pwd`, and `close` | `open-close-success` |
| Username and password prompts | `auth-prompt`, `auth-retry`, |
|  | `auth-upload-retry` |
| Remote glob auth rejection | `auth-remote-glob-failure` |
| Repeated rejected credentials | `auth-repeated-rejection` |
| Aborted authentication | `auth-abort-username`, `auth-abort-password` |
| Overlong credentials | `auth-username-too-long`, `auth-password-too-long` |
| `quit`, `exit`, `bye` | `commands-aliases`, `quit-aliases`, `bye-alias` |
| `set`, `unset`, `describe`, `echo` | `set-options`, `invalid-options` |
| `lpwd`, `lcd`, `lls` | `local-commands` |
| Failed local directory change | `local-commands` |
| Missing `ls` executable for `lls` | `local-ls-failure` |
| Failed `lls` process creation | `ls-fork-failure` |
| Unknown command; argument errors | `unknown-command`, `argument-errors` |
| `ls`, `cd`, `pwd` | `resource-commands`, `resource-missing` |
| Collection href mismatch | `cd-mismatched-href` |
| `ls` date output | `ls-recent-time`, `ls-unknown-time` |
| Executable resource marker | `ls-executable-resource` |
| Readline remote path completion | `remote-completion` |
| Remote `mget` glob expansion | `remote-glob`, `remote-glob-missing` |
| `mkcol`, `mkdir`, `rmcol` | `resource-commands` |
| `delete`, `rm`, `copy`, `cp` | `resource-commands`, `resource-missing` |
| Copy into redirected collection | `copy-redirected-collection` |
| `move`, `mv`, `rename` | `resource-commands`, `resource-missing` |
| Missing remote listing | `resource-missing` |
| PROPFIND resource errors | `propfind-status-errors` |
| `get`, `resumeget`, `put` | `get-put-transfer`, `zero-length-get`, |
|  | `get-reconnect` |
| Existing local download destination | `get-existing-destination` |
| `mget`, `mput` | `get-put-transfer`, `remote-glob` |
| Nested remote wildcard path | `remote-glob-nested` |
| Remote glob listing error | `remote-glob-propfind-error` |
| File prefix in a remote glob | `remote-glob-file-prefix` |
| Remote glob skips a short href | `remote-glob-short-href` |
| Interrupt during remote glob expansion | `remote-glob-interrupt` |
| `cat`, `head`, `less`, `more` | `content-commands`, `pager-signal-recover` |
| Pager exits with an error | `content-commands` |
| Pager could not be started | `pager-spawn-failure` |
| Default pager when `PAGER` is unset | `pager-default-fallback` |
| `edit` | `content-commands` (edited server bytes asserted) |
| Edit lock rejected | `edit-lock-failure` |
| Edit OPTIONS failure | `edit-options-failure` |
| No-change edit keeps an existing lock | `edit-no-change-keeps-lock` |
| Edit temporary file resource limit | `edit-temp-create-failure` |
| Editor replaces its temporary file with a socket | `edit-temp-socket` |
| Failed version status probe during edit | `edit-vcr-probe-failure` |
| Concurrent edit protection | `edit-etag-conflict`, `edit-etag-update` |
| Edit version-controlled resources | `edit-versioned-resource` |
| Default editor lookup | `edit-default-editor` |
| Removed editor temp file; refused upload retry | `edit-temp-removed`, |
|  | `edit-upload-retry` |
| Refused collection edit; unchanged edit | `content-commands` |
| Missing local upload sources | `transfer-missing` |
| Failed local download destinations | `transfer-missing` |
| Cancelled GET; invalid resume target | `get-cancel`, `transfer-missing` |
| Remote GET 404 | `transfer-missing`, `server-errors` |
| WebDAV 405 and 409 errors | `server-errors` |
| `propnames`, `propget` | `property-commands`, `property-errors`, |
|  | `property-no-result`, `property-allprop-error` |
| Empty `propnames` result | `propnames-empty` |
| `propset`, `propdel` | `property-commands`, `property-errors` |
| `chexec` | `property-commands`, `property-errors`, `extension-unsupported` |
| `chexec` OPTIONS failure | `chexec-options-failure` |
| `lock`, `unlock` | `lock-commands`, `lock-steal`, `lock-errors` |
| Unlock using a prompted token | `unlock-with-token` |
| Cancel unlock without a token | `unlock-without-token` |
| Delete a locked resource | `delete-locked-resource` |
| `discover`, `steal` | `lock-commands`, `lock-steal`, `lock-errors` |
| Lock display values | `lock-display-fields`, `lock-display-optional-timeout` |
| Lock redirect response | `lock-redirect` |
| `showlocks` | `lock-commands`, `lock-steal` |
| `lockowner`, `lockscope`, `lockdepth` | `lock-commands`, `lock-errors` |
| Unsupported lock and executable support | `extension-unsupported` |
| `propedit` | Excluded: disabled in `upstream/cadaver/src/commands.c` |
| `search` | `search-commands`, `search-errors`, `search-grammar`, |
|  | `search-pager`, `search-dead-properties` |
| Invalid SEARCH grammar | `search-invalid-grammar` |
| Missing SEARCH response href | `search-malformed-response` |
| SEARCH property outside response | `search-prop-outside-response` |
| SEARCH property closes without response | |
|  | `search-prop-close-without-current` |
| SEARCH response closes without current response | |
|  | `search-response-close-without-current` |
| `version`, `checkin`, `checkout` | `version-commands`, `version-errors` |
| `uncheckout`, `history`, `label` | `version-commands`, `version-errors` |
| `logout` | `logout` |
| Unsupported versioning support | `version-unsupported` |
| Malformed version report | `version-malformed-report` |
| Version report href outside response | `version-href-outside-response` |
| Version report property outside response | `version-prop-outside-response` |
| Version report closes property after nested response | |
|  | `version-prop-close-without-current` |

This inventory follows the C client's command and alias tables in
`upstream/cadaver/src/commands.c`. It includes SEARCH and DeltaV. The
`get-put-transfer` case checks downloaded and uploaded bytes. `plain-transfer`
checks progress output when stdout is not a terminal.

## Runtime options and profiles

`set-options` covers `tolerant`, `overwrite`, `expect100`, `utf8`, `quiet`,
`searchall`, `keepalive`, `lockowner`, `lockstore`, `editor`, `client-cert`,
`client-cert-uri`, `namespace`, `pager`, `proxy`, `proxy-port`, `systemproxy`,
`searchorder`, `searchdorder`, `debug`, `lockscope`, `lockdepth`, and
`searchdepth`. It also checks resetting the handled options.
`system-proxy-option` checks system proxy setup. `invalid-options` covers
invalid values, missing values, and invalid `unset` arguments.

`search-commands` tests search options and result handling. `search-errors`
checks a missing collection. `version-commands` checks history, labels,
checkin, and uncheckout. `version-errors` and `version-unsupported` assert
that failed operations leave server state unchanged. `logout` checks
reauthentication on the next request. `readline-prompt`, `eof`, and
`input-echo` run with both profiles. `input-echo` covers escaped arguments
and comments.

Each case compares its exit status and either its PTY output or its stdout and
stderr. Case-specific terminal normalizations apply to actual output before
comparison. Comparison normalizations apply to both expected and actual PTY
output. The progress frame normalization removes timing-dependent transfer
progress. Other output, status, and local or remote results remain checked.
The `remote-glob-interrupt` case compares match names without requiring a
stable order.

The runner replaces dynamic server ports and temporary contract paths before
comparing output. It can stage PTY input at output markers, send readline input
one key at a time, set terminal width, and send signals. The
`client-cert-uri-encrypted` case uses 160 columns. Other cases use 80.
Readline-only cases are excluded from the no-readline profile.

The PTY runner starts each child in a separate session and cleans its process
group on timeout or shutdown. A descendant that starts a new session is outside
the cleanup group. The harness tests cover PTY parent exit and timeout cleanup.

The `transfer-missing` and `server-errors` cases assert local-file and remote
resource outcomes in addition to their terminal fixtures. Normal runs do not
rewrite fixtures. C and Rust differences remain visible.
