# CLI Contract Test Design

## Intent

Build a black-box test suite that defines cadaver's command-line interface as a
contract. The same suite must run against the current C program and a future
equivalent implementation in another language. It should compare exact
user-visible output and verify that operations succeed against a controlled
local WebDAV server.

## Goals

- Cover startup flags, interactive commands, aliases, options, input parsing,
  success output, prompts, and error messages.
- Compare exact output, including terminal output captured through a
  pseudo-terminal (PTY).
- Keep expected transcripts in the repository. Capture them from the current
  C implementation and review changes to them as contract changes.
- Let the runner launch a supplied executable without depending on that
  executable's language or build system.
- Exercise WebDAV operations against a deterministic local server and check
  resulting resources and local files.
- Use coverage from the original C implementation to find command paths and
  messages that the contract cases do not reach.

## Non-goals

- Matching exact HTTP methods, headers, XML serialization, or other request
  details. Tests check server-visible outcomes instead.
- Making source coverage portable across implementation languages. Coverage
  informs the original C test inventory, while the black-box cases define the
  portable contract.
- Testing unrelated neon library internals. Neon has a separate suite.

## Constraints and choices

- Initial baseline: Linux.
- Build profiles: readline enabled and readline disabled. Run the contract
  suite against both profiles. Keep profile-specific expected output where
  behavior differs, and share fixtures where it does not.
- Test runner and local server: Python 3, using the standard library unless
  implementation work shows a specific need for another dependency.
- Interactive sessions use a PTY. Non-interactive startup and output cases may
  use pipes so stdout and stderr remain distinguishable.
- Each test uses isolated HOME, working directories, environment variables,
  local server state, and temporary files. Fix locale and terminal settings so
  expected output is repeatable.
- The runner accepts a target executable path. It does not build or inspect the
  implementation under test.
- Contract fixtures are generated from the current C implementation during
  development, then checked in. Normal test runs compare against fixtures and
  never rewrite them.
- Coverage is collected separately for instrumented builds of the current C
  implementation. It is used to spot gaps in tested commands, inputs, and
  messages, not as a pass criterion for other implementations.

## Design outline

The suite is an external test client. Each case launches the program with a
controlled environment, supplies command-line arguments and/or terminal input,
and records exit status and output. Cases that perform network operations
start a local WebDAV server with predictable resources and state. After the
program exits, the case checks the server's resulting state and any local file
contents. A case contains its inputs, expected output fixture, and outcome
checks.

The WebDAV server implements only the behavior needed for the command
contracts. Each case starts from a reset, documented fixture with a root
collection, nested collection, and representative file resources. The fixture
can add dedicated resources for locks, properties, search, and versioning.
The server returns controlled success and failure responses. Tests assert the
resulting server state and do not expose its internal request log as a
contract. Its supported behavior is derived from the command inventory,
including uploads and downloads, collections, copy/move/delete, properties,
locks, search, and versioning where the required server behavior can be
provided.

PTY cases compare the combined terminal byte stream, including input echo
and terminal control sequences, without normalizing line endings. The runner
fixes terminal dimensions, TERM, locale, and echo behavior. Pipe-based cases
compare stdout and stderr separately. Every process has a fixed timeout, with
case-level overrides only for operations that need more time. Cleanup closes
the PTY and stops the local server even when a case times out or fails.

The interface inventory starts from the command table and aliases in
`src/commands.c`, startup argument parsing and rc-file handling in
`src/cadaver.c`, and runtime options and their messages in `src/options.c`.
It includes help, invalid arguments, disconnected commands, URL and connection
failures, and normal operation results. The manual in `doc/cadaver.1` and help
output are cross-checks for completeness.

For the original C program, build coverage-enabled readline and non-readline
profiles, run the same suite, and inspect line and branch reports with gcov or
an equivalent toolchain report. Use uncovered user-facing paths to add
contract cases. Coverage tooling and report formats remain outside the
implementation-neutral test runner.

## Acceptance criteria

- Every command and alias, startup flag, and user-settable option is accounted
  for in a checked-in interface inventory and has a relevant contract case or
  an explicit reason it cannot be exercised by the local fixture.
- Both readline profiles run the same applicable case inventory. Their
  expected output differences are intentional and checked in.
- Cases compare exact output and exit status. Cases that contact WebDAV also
  verify the resulting server state and, where applicable, local files.
- The runner can run against a user-supplied executable without compiling or
  linking it.
- Fixture updates are explicit and reviewable. A normal test run cannot
  silently refresh expected output.
- Coverage reports for the original C program identify uncovered command and
  error paths for follow-up. Coverage percentage alone is not an acceptance
  target.
