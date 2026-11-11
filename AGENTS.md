# Repository guide

## Project

`cadaver` is a C command-line WebDAV client. The main application is in `src/`.
It uses the neon HTTP/WebDAV library, supports an interactive command loop, and
also has configure-time portability and localization support.

## Source map

- `src/cadaver.c`: program entry point, connection/session lifecycle, command
  loop, credentials, TLS setup, readline integration, signal handling, and
  terminal output.
- `src/cadaver.h`: shared session/resource types and application interfaces.
  `struct session` is the active WebDAV connection state.
- `src/commands.c`: command implementations and command dispatch table. It
  handles file transfer, collection operations, properties, locks, local file
  commands, and command output. `src/commands.h` declares command helpers and
  native-path/URI-path conversions.
- `src/cmdline.c` and `src/cmdline.h`: parsing command input and expanding
  remote path globs.
- `src/ls.c`: WebDAV resource listing, response parsing, and resource-list
  management used by listing and related operations.
- `src/search.c`: WebDAV SEARCH request generation, query parsing, response
  handling, and result display.
- `src/version.c`: WebDAV version-control operations, including version
  reports, check-in/out, history, labels, and version-controlled resource
  detection.
- `src/edit.c`: download/edit/upload flow for editing a remote resource.
- `src/options.c` and `src/options.h`: client option definitions, values, and
  `set`/`unset`/`describe` behavior.
- `src/common.c`, `src/common.h`: shared low-level application helpers.
- `src/utils.c`, `src/utils.h`: miscellaneous utilities and version-related
  support.
- `src/i18n.h`: localization helper macros.
- `lib/`: portability replacements and compatibility helpers selected by
  configure checks. This includes fallback implementations for functions and
  facilities such as `getopt`, `fnmatch`, `getpass`, and `netrc`.
- `neon/`: the neon Git submodule, a C HTTP and WebDAV client library used by
  cadaver. Clone with submodules when building from a fresh checkout.
  - `neon/src/`: library implementation and public headers. Files are organized
    by feature, including sessions and sockets, requests, authentication,
    URI/string utilities, XML/WebDAV properties, locks, and TLS backends.
    `neon/src/README` describes this as the embeddable library source.
  - `neon/test/`: neon's standalone test suite and its shared test helpers.
    `test/common/` contains test harness utilities; `test/htdocs/` holds test
    data. `test/STATUS` tracks protocol requirements and test coverage.
  - `neon/macros/`: Autoconf support for applications embedding neon.
  - `neon/doc/`: library documentation; `neon/po/`: library translations.
- `po/`: gettext catalogs and localization build inputs.
- `doc/cadaver.1`: installed command-line manual.
- `m4/`: Autoconf macros used by the configure process.
- `.github/workflows/`: build matrix and spelling checks.

## How the pieces fit

`main` in `src/cadaver.c` initializes options and connection support, then
reads and executes commands. Command metadata and handler routing live in
`src/commands.c`; shared command IDs and session state are declared in
`src/cadaver.h`. Network operations use neon through the active session.
Resource listing and parsing are shared through the interfaces in
`src/cadaver.h`. Keep URI paths (escaped UTF-8) distinct from native terminal
paths; the conversion helpers are declared in `src/commands.h`.

When adding a command, update the command metadata/dispatch in
`src/commands.c` and the command ID or alias definitions as required by the
notes in `src/cadaver.h`. Update help text and `doc/cadaver.1` when command
behavior or user-facing options change. Search `src/commands.c` and
`src/cadaver.h` for existing patterns before adding a new handler.

## Build and checks

The documented checkout build is:

```sh
./autogen.sh
./configure --disable-nls
make
```

`README.md` recommends cloning with `--recurse-submodules`. `configure.ac`
selects bundled or system neon and checks for optional platform facilities.
CI runs configure and make across bundled/system neon and warning settings,
with `make install` in selected jobs. CI does not run an application test
suite.

The top-level Makefile has no `check` or `test` target, and there are no
cadaver-specific test files. The neon submodule has a standalone test suite
in `neon/test/`. It covers library units and behavior for URI/string/utilities,
sessions, requests,
authentication, sockets, redirects, XML, WebDAV properties and locks, and
optional compression and TLS features. `neon/test/common/` provides the shared
harness. The selected set depends on neon's configure options and available
libraries. The suite checks neon, not cadaver. `neon/test/README` describes the
suite, and `neon/test/STATUS` records protocol coverage.

To run neon tests, use a standalone neon build, rather than cadaver's top-level
build. From a separate neon checkout or a clean worktree of the submodule:

```sh
./autogen.sh
./configure
make -C test check
```

Run `make -C test` to compile the selected tests without running them. The
`check` target runs those tests through `neon/test/run.sh`. The
`neon/test/run-tests.sh` script is for the separately installed neon test
suite, not the in-tree test target.

For application compile checks, use the configure/make flow above. CI enables
`-Werror` in its warnings matrix. To regenerate configure inputs after editing
Autoconf files, run `./autogen.sh` first.
