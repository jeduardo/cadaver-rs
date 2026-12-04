# CLI Contract Test Suite Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use
> superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use
> checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add an exact-output CLI contract suite that runs against cadaver or
another supplied implementation and verifies WebDAV operation outcomes.

**Architecture:** A Python 3 standard-library runner launches a supplied
binary with pipes or a pseudo-terminal, compares output with checked-in
fixtures, and checks local file and WebDAV state. A deterministic local server
supports the operations represented in the interface inventory. Coverage of
instrumented C builds guides test additions but is separate from the portable
contract.

**Tech Stack:** Python 3 standard library, Autoconf, C compiler coverage tools
(gcov or equivalent), GitHub Actions.

**Spec:** `docs/superpowers/specs/2026-11-11-cli-contract-tests-design.md`

## Global Constraints

- Initial baseline: Debian 12 (Bookworm) in a Linux container.
- Build profiles: readline enabled and readline disabled. Run the contract
  suite against both profiles.
- Test runner and local server: Python 3, using the standard library unless
  implementation work shows a specific need for another dependency.
- Interactive sessions use a PTY. Non-interactive startup and output cases may
  use pipes so stdout and stderr remain distinguishable.
- Each test uses isolated HOME, working directories, environment variables,
  local server state, and temporary files.
- The runner accepts a target executable path. It does not build or inspect the
  implementation under test.
- Normal test runs compare against fixtures and never rewrite them.
- Coverage informs the original C test inventory, not pass/fail for another
  implementation.

## Review Focus

- PTY echo and readline differences can break exact transcripts. Test capture
  in Task 4 and both readline profiles in Task 5.
- Invalid startup flags and missing HOME or rc files can exit before the normal
  command loop. Cover their output and status in Task 5.
- Spaces, UTF-8 names, and local file errors can change displayed paths or
  transfer results. Cover them in Task 6.
- WebDAV error responses can produce different messages and partial state
  changes. Check both output and resulting state in Tasks 3, 6, and 7.
- Locks, properties, SEARCH, and DeltaV extensions need server behavior that
  supports real command results. Exercise their supported success and error
  cases in Task 7.

---

## File structure

- `m4/readline.m4`: detect readline support and define the feature macro used
  by cadaver.
- `tests/contract/build_profiles.py`: build both profiles in separate
  directories and print their binary paths.
- `tests/contract/test_build_profiles.py`: verify the configured profiles and
  executables.
- `tests/contract/helpers/`: controlled pager and editor programs for commands
  that launch external tools.
- `tests/contract/harness.py`: process, pipe, PTY, timeout, and environment
  helpers.
- `tests/contract/test_harness.py`: tests for exact pipe and PTY capture,
  status reporting, and timeout cleanup.
- `tests/contract/webdav_server.py`: deterministic, resettable local WebDAV
  server and resource state.
- `tests/contract/test_webdav_server.py`: direct tests of server fixtures and
  resulting state.
- `tests/contract/cases.py`: reusable case definitions and fixture paths.
- `tests/contract/test_contract.py`: discover and execute cases against the
  supplied program.
- `tests/contract/INTERFACE.md`: command, alias, startup flag, and option
  inventory linked to case IDs or an explanation for exclusions.
- `tests/contract/fixtures/common/`: expected output shared by both profiles.
- `tests/contract/fixtures/readline/` and `no-readline/`: profile-specific
  expected output and exit status overrides.
- `tests/contract/README.md`: build, run, and intentionally update fixtures.
- `.github/workflows/ci.yml`: run the suite on the fixed Linux baseline for
  both build profiles.

## Task 1: Make readline build profiles real

**Files:**
- Modify: `m4/readline.m4`
- Create: `tests/contract/build_profiles.py`
- Create: `tests/contract/test_build_profiles.py`

**Interfaces:**
- Produces: `python3 tests/contract/build_profiles.py --output-dir PATH`
  that builds `PATH/readline/cadaver` and `PATH/no-readline/cadaver`.
- Produces: two configure/build profiles whose `config.h` and executable
  consistently select readline or the fallback input loop.

- [x] **Step 1: Write the failing profile test**

Create a Python `unittest` that calls `build_profiles.py` in temporary
build directories. The helper configures the default readline profile and
`--disable-readline` profile, builds both, and prints their binary paths. The
test checks `config.h` for `HAVE_LIBREADLINE` in only the enabled build and
checks that both binaries exist.

- [x] **Step 2: Run the profile test and confirm the missing helper**

Run `./autogen.sh`, then:

```sh
python3 -m unittest discover -s tests/contract -p \
  'test_build_profiles.py' -v
```

Expected: FAIL because the test calls `build_profiles.py`, which is not
implemented yet.

- [x] **Step 3: Implement the profile build helper**

Implement `build_profiles.py` to build both profiles in separate directories
with `--disable-nls --with-included-neon --with-ssl=openssl`. Run the profile
test. Expected: FAIL because the enabled `config.h` lacks the
`HAVE_LIBREADLINE` macro used by cadaver.

- [x] **Step 4: Fix configure detection**

Update `CHECK_READLINE` in `m4/readline.m4` to define
`HAVE_LIBREADLINE` only when the readline library and one supported readline
header are available. Preserve `--disable-readline` as an explicit fallback
profile. Have `build_profiles.py` fail if the enabled build cannot find
readline rather than silently using the fallback.

- [x] **Step 5: Verify both profiles build and select the expected path**

Run `./autogen.sh` and the profile test again. Expected: both temporary
configurations build, only the enabled configuration defines
`HAVE_LIBREADLINE`, and the helper prints both executable paths.

- [x] **Step 6: Commit**

```sh
git add m4/readline.m4 tests/contract/build_profiles.py \
  tests/contract/test_build_profiles.py
git commit -m "build: make readline profiles explicit"
```

## Task 2: Add the implementation-neutral process harness

**Files:**
- Create: `tests/contract/harness.py`
- Create: `tests/contract/test_harness.py`
- Create: `tests/contract/run.py`

**Interfaces:**
- Produces: `RunResult(exit_code: int, stdout: bytes, stderr: bytes,
  terminal: bytes, timed_out: bool)` and
  `run_program(binary: Path, arguments: Sequence[str], input_bytes: bytes,
  cwd: Path, env: Mapping[str, str], use_pty: bool,
  timeout_seconds: float) -> RunResult`.
- Produces: `python3 tests/contract/run.py --binary PATH --profile PROFILE`
  with optional `--case CASE_ID` and explicit `--update-fixtures` flags.

- [x] **Step 1: Test pipe capture, PTY capture, and exit status**

Add `unittest` cases that launch `sys.executable -c` child programs. Assert
that pipe mode preserves stdout and stderr separately, PTY mode returns one
combined byte stream including echoed input, and both modes retain the exact
exit status.

- [x] **Step 2: Run the harness tests and confirm failure**

Run:

```sh
python3 -m unittest discover -s tests/contract -p 'test_harness.py' -v
```

Expected: FAIL because `run_program` is not implemented.

- [x] **Step 3: Implement process capture and cleanup**

Implement `run_program` with a fixed `argv[0]` of `cadaver` while executing
the supplied binary path. Create `/tmp/cadaver-contract` exclusively and fail
if it already exists. Reset its HOME and work directories per case, run cases
serially, and remove only the workspace created by the runner. Set PTY size to
80 by 24 and fix terminal echo, TERM, and locale. Capture exact bytes, enforce
a 15-second default timeout, and always clean up the process and PTY. Allow
explicit case-level timeout overrides.

- [x] **Step 4: Add tests for timeout cleanup and runner argument validation**

Verify a timed-out child is stopped and reaped, and invalid binary/profile
arguments return a non-zero runner status with a stable diagnostic.

- [x] **Step 5: Verify harness tests**

Run:

```sh
python3 -m unittest discover -s tests/contract -p 'test_harness.py' -v
```

Expected: PASS for pipe capture, PTY capture, status, timeout, and CLI
validation.

- [x] **Step 6: Commit**

```sh
git add tests/contract/harness.py tests/contract/test_harness.py \
  tests/contract/run.py
git commit -m "test: add CLI process harness"
```

## Task 3: Implement and test the deterministic WebDAV fixture

**Files:**
- Create: `tests/contract/webdav_server.py`
- Create: `tests/contract/test_webdav_server.py`

**Interfaces:**
- Produces: `WebDAVServer.start() -> None`, `.reset() -> None`,
  `.snapshot() -> dict[str, ResourceState]`, and `.close() -> None`.
- Produces: `ResourceState(path: str, is_collection: bool, content: bytes,
  modified: str, properties: dict[str, str], lock_token: str | None,
  versions: tuple[bytes, ...], labels: tuple[str, ...])`.
- Produces: a reset state containing `/`, `/collection/`,
  `/collection/readme.txt`, and a fixed modification time.

- [x] **Step 1: Write tests for reset state and core WebDAV outcomes**

Use Python `http.client` tests to assert the initial fixture, then check
`OPTIONS`, `HEAD`, `GET`, `PUT`, `PROPFIND`, `MKCOL`, `DELETE`, `MOVE`, and
`COPY` results and state. Add controlled failure and HTTP Basic authentication
responses, and assert failures leave resource state unchanged.

- [x] **Step 2: Run server tests and confirm failure**

Run:

```sh
python3 -m unittest discover -s tests/contract \
  -p 'test_webdav_server.py' -v
```

Expected: FAIL because the server and state model are absent.

- [x] **Step 3: Implement resettable server state**

Implement a standard-library HTTP server bound to `127.0.0.1:18080`. Fail
clearly if the port is occupied. Reset in-memory resources before each case.
Use fixed resource timestamps and deterministic status bodies. Do not expose
request logs as part of assertions. Support configured Basic authentication
for `.netrc` cases.

- [x] **Step 4: Verify server behavior and cleanup**

Run the server tests again. Confirm all supported methods return expected
status, state snapshots match results, and the server shuts down after test
failures.

- [x] **Step 5: Commit**

```sh
git add tests/contract/webdav_server.py \
  tests/contract/test_webdav_server.py
git commit -m "test: add local WebDAV fixture server"
```

## Task 4: Add contract case execution and profile fixtures

**Files:**
- Modify: `tests/contract/harness.py`
- Modify: `tests/contract/run.py`
- Create: `tests/contract/cases.py`
- Create: `tests/contract/test_contract.py`
- Create: `tests/contract/fixtures/common/`
- Create: `tests/contract/fixtures/readline/`
- Create: `tests/contract/fixtures/no-readline/`

**Interfaces:**
- Consumes: `run_program` and `WebDAVServer` from Tasks 2 and 3.
- Produces: `Case(id: str, arguments: tuple[str, ...], input_bytes: bytes,
  use_pty: bool, timeout_seconds: float, expected_status: int,
  fixture_dir: Path, outcome_checks: tuple[OutcomeCheck, ...])` definitions.
- Produces: `OutcomeCheck = Callable[[WebDAVServer, Path], None]` callbacks
  that assert server state and local file contents after process completion.

- [x] **Step 1: Test exact fixture comparison and profile selection**

Add runner tests with a tiny child process and temporary fixture files. Assert
that byte differences, exit status differences, and selecting the wrong
profile fail the case. Assert a passing case never modifies fixture files.

- [x] **Step 2: Run the tests and confirm failure**

Run:

```sh
python3 -m unittest discover -s tests/contract \
  -p 'test_contract.py' -v
```

Expected: FAIL because case discovery and fixture comparison are absent.

- [x] **Step 3: Implement case discovery and comparison**

Add the `Case` data type and runner flow. Each case records `id`, `arguments`,
`input_bytes`, `use_pty`, `timeout_seconds`, and optional server and local-file
outcome checks. In PTY mode compare the combined terminal bytes exactly,
including input echo and control sequences. In pipe mode compare stdout and
stderr independently. Compare exit status and outcomes. Keep fixture
regeneration behind the explicit `--update-fixtures` flag.

- [x] **Step 4: Add fixture output format and profile setup**

Store `status.txt` and the applicable `stdout.txt`, `stderr.txt`, or
`terminal.txt` as reviewable files under `fixtures/common/<case-id>/` or a
profile override. Load a profile override first, then fall back to the common
fixture. Reset HOME and cwd under `/tmp/cadaver-contract` per case. Set
`LC_ALL=C.UTF-8`, `TERM=xterm`, and 80-by-24 terminal dimensions.

- [x] **Step 5: Verify fixture comparison behavior**

Run the contract unit tests. Expected: PASS for exact comparisons, profile
selection, server outcome checks, and the no-rewrite default.

- [x] **Step 6: Commit**

```sh
git add tests/contract/harness.py tests/contract/run.py \
  tests/contract/cases.py tests/contract/test_contract.py \
  tests/contract/fixtures
git commit -m "test: add exact CLI fixture comparison"
```

## Task 5: Cover startup, interactive basics, options, and local commands

**Files:**
- Modify: `tests/contract/cases.py`
- Modify: `tests/contract/test_contract.py`
- Create: `tests/contract/INTERFACE.md`
- Create: `tests/contract/fixtures/readline/`
- Create: `tests/contract/fixtures/no-readline/`

**Interfaces:**
- Consumes: the case runner from Task 4.
- Produces: an inventory of all startup flags, command names and aliases,
  runtime options, and case IDs.

- [x] **Step 1: Add cases from the startup and command inventory**

Cover `-h`/`--help`, `-V`/`--version`, `-t`/`--tolerant`,
`-r`/`--rcfile`, `-p`/`--proxy`, the invalid `-e` form, invalid flags,
missing or extra URL arguments, missing HOME, and unreadable rc files. Cover
`help`, `h`, `?`, `about`, `open`, `close`, `quit`, `exit`, `bye`, `set`,
`unset`, `describe`, `echo`, `lpwd`, `lcd`, and `lls`, plus unknown commands,
argument-count errors, and disconnected commands. Exercise every option:
`tolerant`, `overwrite`, `expect100`, `utf8`, `quiet`, `searchall`,
`keepalive`, `lockowner`, `lockstore`, `editor`, `client-cert`,
`client-cert-uri`, `namespace`, `pager`, `proxy`, `proxy-port`, `systemproxy`,
`searchorder`, `searchdorder`, `debug`, `lockscope`, `lockdepth`, and
`searchdepth`. Test invalid values for handled options, and readline and
no-readline prompt, EOF, and input-echo behavior.

- [x] **Step 2: Capture the original CLI baseline**

Build both profiles from Task 1. Run these cases against the current C
binaries with `--update-fixtures`, then review the generated bytes and status
files. Expected: fixtures reflect current output and any unstable workspace
paths are fixed before acceptance.

- [x] **Step 3: Verify stable cases and inventory**

Run without update mode and fix case setup until exact comparisons pass. Use a
controlled rc file and `.netrc` where relevant. Record every command and alias
in `INTERFACE.md`, linked to case IDs or a reason it cannot be exercised.

- [x] **Step 4: Verify startup and local command coverage**

Run the selected cases against both profiles. Expected: all cases pass, the
readline-specific prompt/completion output is explicit, and other cases share
fixtures only when their exact bytes match.

- [x] **Step 5: Commit**

```sh
git add tests/contract/cases.py tests/contract/test_contract.py \
  tests/contract/INTERFACE.md tests/contract/fixtures
git commit -m "test: cover startup and interactive CLI"
```

## Task 6: Cover transfers and core resource commands

**Files:**
- Modify: `tests/contract/cases.py`
- Modify: `tests/contract/test_contract.py`
- Modify: `tests/contract/webdav_server.py`
- Modify: `tests/contract/test_webdav_server.py`
- Create: `tests/contract/helpers/fake-editor.py`
- Create: `tests/contract/helpers/fake-pager.py`
- Create: `tests/contract/fixtures/readline/`
- Create: `tests/contract/fixtures/no-readline/`

**Interfaces:**
- Consumes: the tested server methods and case runner from Tasks 3 and 4.
- Produces: passing cases for listing, navigation, file transfer, local path
  handling, and resource operations.

- [x] **Step 1: Add command cases and outcome checks**

Cover `ls`, `cd`, `pwd`, `get`, `resumeget`, `put`, `mget`, `mput`, `cat`,
`less`, `head`, `edit`, `mkcol`, `rmcol`, `delete`, `copy`, `move`, and
`rename`, including aliases `more`, `mkdir`, `rm`, `cp`, and `mv`. Use
controlled pager and editor helpers for `less` and `edit`. Check downloaded
bytes, uploaded bytes, and final server resource state. Include names with
spaces and UTF-8, missing local files, missing remote resources, and
representative server errors.

- [x] **Step 2: Run cases and identify missing server behavior**

Run each new case against the original C build and server. Expected: tests fail
for unsupported server responses or fixture comparison, while successful
operations assert state beyond the printed transcript.

- [x] **Step 3: Add only required fixture server behavior**

Extend the server to support the cases above with fixed response bodies and
resource timestamps. Add direct server tests for each new state change before
using the operation from cadaver.

- [x] **Step 4: Capture and verify both profile fixtures**

Capture outputs from the original C binaries, review every output fixture, and
run the cases without update mode. Expected: exact output, exit status, and
server or file outcome checks pass in both profiles.

- [x] **Step 5: Update the interface inventory and commit**

Link every core resource command and alias to its cases in
`tests/contract/INTERFACE.md`, then commit the server, cases, and fixtures.

```sh
git add tests/contract
git commit -m "test: cover core resource command contract"
```

## Task 7: Cover properties, locks, search, and version control

**Files:**
- Modify: `tests/contract/cases.py`
- Modify: `tests/contract/test_contract.py`
- Modify: `tests/contract/webdav_server.py`
- Modify: `tests/contract/test_webdav_server.py`
- Modify: `tests/contract/INTERFACE.md`
- Create: `tests/contract/fixtures/readline/`
- Create: `tests/contract/fixtures/no-readline/`

**Interfaces:**
- Consumes: the runner and resource state model from earlier tasks.
- Produces: cases for every remaining implemented WebDAV command and runtime
  option, or a documented reason an operation cannot be checked locally.

- [x] **Step 1: Add cases for properties, locks, and extensions**

Cover `propnames`, `propget`, `propset`, `propdel`, `chexec`, `lock`,
`unlock`, `discover`, `steal`, `showlocks`, `search`, `version`, `checkin`,
`checkout`, `uncheckout`, `history`, `label`, and `logout`. Exercise every
remaining option from `src/options.c`, including `debug`, `lockscope`,
`lockdepth`, `searchdepth`, `searchorder`, and `searchdorder`. Include invalid
search syntax, unsupported responses, missing resources, and lock/property
failure messages. Mark disabled `propedit` as an explicit inventory exclusion.

- [x] **Step 2: Run cases and confirm server gaps**

Run cases against the current C binary and local fixture. Expected: all
unhandled protocol behavior is exposed before fixture capture, and each
successful mutation has a resulting state assertion.

- [x] **Step 3: Implement the required fixture extension behavior**

Add deterministic property storage, lock ownership and tokens, DASL search
results, and DeltaV response state needed by the cases. Add unit tests for
server success and failure state transitions.

- [x] **Step 4: Capture and verify exact output in both profiles**

Capture outputs from the original C binaries. Run all extension cases without
fixture update mode. Expected: output, status, and state checks pass in both
profiles.

- [x] **Step 5: Complete and check the inventory**

Ensure every command, alias, startup flag, and user-settable option in source
has case IDs or an explicit exclusion in `INTERFACE.md`. Compare the inventory
with `src/commands.c`, `src/cadaver.c`, `src/options.c`, and `doc/cadaver.1`.

- [x] **Step 6: Commit**

```sh
git add tests/contract
git commit -m "test: cover WebDAV command contract"
```

## Task 8: Add C coverage reporting, usage docs, and CI runs

**Files:**
- Modify: `tests/contract/build_profiles.py`
- Create: `tests/contract/README.md`
- Create: `tests/contract/coverage.sh`
- Modify: `.github/workflows/ci.yml`

**Interfaces:**
- Consumes: the complete contract runner and both profiles.
- Produces: `tests/contract/build_profiles.py --output-dir PATH --coverage`
  using `CFLAGS='-O0 -g --coverage'` and `LDFLAGS='--coverage'`.
- Produces: `tests/contract/coverage.sh --output-dir PATH`, which builds both
  profiles, runs the contract suite, and writes gcov line and branch reports.
- Produces: a GitHub Actions job using Debian Bookworm that runs both
  profiles.

The C-specific CI job in this task was not added to `cadaver-rs`. Later CI
scope is Rust-only and does not check out the C submodule.

- [-] **Step 1: Test CI and coverage entry points**

Add a GitHub Actions job on `ubuntu-22.04` with the
`debian:bookworm-slim` job container. Install Git, Autoconf, Automake,
Build Essential, gettext, ncurses, readline, OpenSSL, libxml2, Libtool,
pkg-config, and Python 3. Check out submodules, run
`./autogen.sh`, build both profiles, and run the contract runner against both
binaries. Run `coverage.sh` on both profiles as a local smoke check and
confirm it rejects missing coverage data.

- [x] **Step 2: Implement coverage and user documentation**

Document `python3 tests/contract/run.py --binary PATH --profile PROFILE`,
the profile names `readline` and `no-readline`, fixture lookup and explicit
updates, and coverage collection. `coverage.sh` builds both instrumented
profiles with `-O0 -g --coverage`, runs the same suite, and emits gcov line and
branch reports. State clearly that source coverage applies to the original C
implementation only.

- [x] **Step 3: Run the full local validation**

Run:

```sh
./autogen.sh
python3 -m unittest discover -s tests/contract -p 'test_*.py' -v
python3 tests/contract/build_profiles.py --output-dir /tmp/cadaver-builds
python3 tests/contract/run.py \
  --binary /tmp/cadaver-builds/readline/cadaver --profile readline
python3 tests/contract/run.py \
  --binary /tmp/cadaver-builds/no-readline/cadaver --profile no-readline
```

Expected: all cases pass in both profiles. Run
`tests/contract/coverage.sh --output-dir /tmp/cadaver-coverage` and review
uncovered command and message paths.

- [-] **Step 4: Verify CI and fixture stability**

Run the CI job locally where possible and verify a normal contract run leaves
fixtures unchanged. The Linux CI job must run both profiles and fail on any
case mismatch.

- [x] **Step 5: Commit**

```sh
git add tests/contract/README.md tests/contract/coverage.sh \
  .github/workflows/ci.yml
git commit -m "ci: run CLI contract suite"
```
