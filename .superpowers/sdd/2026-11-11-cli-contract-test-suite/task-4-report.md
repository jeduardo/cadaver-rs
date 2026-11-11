# Task 4 implementation report

## Status

Implemented and committed exact-output contract case execution. The case inventory is intentionally empty (`CASES = ()`); the runner reports this explicitly until Task 5 supplies cases.

## Changes

- `tests/contract/cases.py`: immutable `Case` dataclass, `OutcomeCheck` callback type, empty inventory.
- `tests/contract/run.py`: profile override/common fixture lookup, exact byte comparison for pipe stdout/stderr and combined PTY terminal, status and timeout checks, server and outcome callback lifecycle, per-case `/tmp/cadaver-contract` reset, `--case`, and opt-in `--update-fixtures`.
- `tests/contract/harness.py`: fixed locale changed to `C.UTF-8`; existing PTY setup already provides 80x24 and TERM.
- `tests/contract/test_contract.py`: exercises exact byte/status mismatch, fixture precedence, callbacks, explicit updates, and normal-run fixture non-rewrite.
- `tests/contract/fixtures/{common,readline,no-readline}/.keep`: establishes fixture layout.

No HTTP request-shape assertions were added.

## TDD evidence

RED: before implementation, the focused Docker unittest command failed to import `cases` (`ModuleNotFoundError`), confirming missing case support. During GREEN, the first callback/no-rewrite test exposed an incorrect temporary fixture root in the test; corrected the test root. The existing harness test also exposed argparse's profile validation occurring before the expected invalid-binary check; changed to explicit profile validation after binary validation.

## Validation

Focused contract tests (Debian Bookworm image):

`docker run --rm -v "$PWD:/work" -w /work cadaver-contract-debian:bookworm bash -lc 'timeout 30s python3 -m unittest discover -s tests/contract -p "test_contract.py" -v'`

Result: 4 tests, OK.

Existing harness tests (same image):

`docker run --rm -v "$PWD:/work" -w /work cadaver-contract-debian:bookworm bash -lc 'timeout 30s python3 -m unittest discover -s tests/contract -p "test_harness.py" -v'`

Result: 5 tests, OK.

## Concerns / limitations

- There are no CLI cases or checked-in expected output transcripts yet; Task 5 must populate `CASES` and fixtures.
- WebDAV starts for each case, using the existing server's fixed port 18080. The runner executes serially, consistent with the current server interface.

## Commit

`56e781489c11f242c770f83fc2acc38c4245d88c` (`test: add exact CLI fixture comparison`). The report itself is outside the Task 4 commit scope.

## Corrective fix round 1

### TDD evidence

RED: added regressions for `Case.fixture_dir` profile selection/wrong-profile rejection, timeout and status failure before fixture updates, preserving a pre-existing `/tmp/cadaver-contract` sentinel, and explicit missing-fixture diagnostics. The initial bounded Debian Docker run failed: the fixture-dir case could not find its binary due the test's malformed script, while pre-existing-workspace, missing-fixture, and update-on-timeout/status tests exposed the existing defects (the first three findings' code defects were addressed in the implementation; corrected the test-script setup before GREEN).

GREEN: `run_case` now resolves profile/common fixtures from each case's fixture root, exclusively creates the workspace and only cleans up a workspace it created. `compare_result` fails immediately on timeout/status mismatch before update logic and identifies absent fixture paths. Focused tests now pass.

### Validation

Ran the exact bounded Docker command from the fix brief:

`docker run --rm -v "$PWD:/work" -w /work cadaver-contract-debian:bookworm bash -lc 'timeout 30s python3 -m unittest discover -s tests/contract -p "test_contract.py" -v && timeout 30s python3 -m unittest discover -s tests/contract -p "test_harness.py" -v'`

Result: contract tests 8/8 OK; harness tests 5/5 OK.

## Corrective fix round 2

### TDD evidence

RED: added `test_server_constructor_failure_removes_created_workspace`; the bounded Debian Docker contract run failed because `/tmp/cadaver-contract` remained after the patched `WebDAVServer` constructor raised (`AssertionError: True is not false`).

GREEN: moved server construction into the workspace cleanup `try/finally`, initialized the server to `None`, and close it only when construction succeeded.

### Validation

Ran the exact bounded Docker command from the fix brief:

`docker run --rm -v "$PWD:/work" -w /work cadaver-contract-debian:bookworm bash -lc 'timeout 30s python3 -m unittest discover -s tests/contract -p "test_contract.py" -v && timeout 30s python3 -m unittest discover -s tests/contract -p "test_harness.py" -v'`

Result: contract tests 9/9 OK; harness tests 5/5 OK.
