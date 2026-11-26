# Expanded Contract Suite Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use
> superpowers:subagent-driven-development or superpowers:executing-plans.
> Steps use checkbox syntax for tracking.

**Goal:** Bring the full Phase 5 contract suite into `cadaver-rs` and run it
through the existing contract and coverage targets.

**Architecture:** Keep the current shared runner and extend it to support the
Phase 5 cases. Merge case definitions, server behavior, helpers, and fixtures
into `tests/contract`. Existing Make targets continue to use this one local
suite.

**Tech Stack:** Python 3, Rust, Make, Cargo, Autotools, and Git submodules.

**Spec:** `docs/superpowers/specs/2026-11-24-expanded-contract-suite-design.md`

## Global Constraints

- Do not change the original `notroj/cadaver` checkout or pinned C submodule.
- Keep C builds in a temporary copy of the submodule.
- Preserve unrelated working-tree changes and
  `tests/contract/__pycache__/`.
- Preserve current Rust-specific fixtures and runner safety behavior.
- Do not add tests for matrix or Make wiring.
- Do not rewrite fixtures during normal runs or hide C/Rust differences.
- Do not commit or push without a separate request.

## Review Focus

- Profile selection must run 136 cases with readline and 135 without it.
  Verify counts in each target's output.
- Interactive input and signal cases must not lose input or hang. Run the
  harness tests and the cases in both profiles.
- TLS cases must use the case's certificate and key and return stable output.
  Run the TLS contract cases in both profiles.
- Resource limits and edit-temp failure injection must affect only the child.
  Run those cases and check cleanup after each run.
- Fixture selection must keep Rust-specific output separate and leave shared
  fixtures unchanged. Inspect the diff and run the four-target matrix.

---

### Task 1: Add the runner support used by the expanded cases

**Files:**
- Modify: `tests/contract/cases.py`
- Modify: `tests/contract/harness.py`
- Modify: `tests/contract/run.py`
- Modify: `tests/contract/test_harness.py`
- Add: `tests/contract/helpers/limited-exec.py`

**Interfaces:**
- Extend `Case` and `c()` for profile lists, staged input, signals, TLS paths,
  file-descriptor and process limits, comparison normalizations, terminal
  width, and readline interrupt input.
- Add `cases_for_profile(cases, profile)` to select cases with no profile
  restriction or a matching profile, and use it in `run.py`.
- Keep the current `run_program` prompt pacing, raw-mode gate, timeout, and
  process-group cleanup behavior.
- Apply child resource limits through `limited-exec.py`, not a Python
  `preexec_fn` in the threaded test runner.

- [ ] Add focused harness tests for staged readline keys, Ctrl-C input,
  output-triggered signals, PTY width, and resource limits. Do not add matrix
  or Make wiring tests.
- [ ] Run the harness tests and confirm the new behavior tests fail for the
  missing support:
  ```sh
  python3 -m unittest discover -s tests/contract \
    -p 'test_harness.py' -v
  ```
  Expected: each new behavior test fails for missing support, with no test
  import errors.
- [ ] Add the case fields and runner behavior needed by those tests.
- [ ] Run the focused harness tests and the full contract Python test suite:
  ```sh
  python3 -m unittest discover -s tests/contract \
    -p 'test_harness.py' -v
  python3 -m unittest discover -s tests/contract -p 'test_*.py'
  ```
  Expected: both commands pass, including existing harness and contract tests.

### Task 2: Add the WebDAV server behavior and helper programs

**Files:**
- Modify: `tests/contract/webdav_server.py`
- Modify: `tests/contract/test_webdav_server.py`
- Modify: `tests/contract/run.py` for TLS server setup and helper preload
- Modify: `tests/contract/process_utils.py` for exited process groups
- Modify: `tests/contract/test_harness.py`
- Add or modify: `tests/contract/helpers/`
- Add or modify: `tests/contract/fixtures/tls/`

**Interfaces:**
- Add only server controls and state used by the expanded case setup and
  outcome checks.
- Keep the current server's dynamic port and reset behavior.
- Build the edit-temp failure injection library from the checked-in C helper
  into a temporary directory. Set the platform's preload variable for the
  child process.
- Keep generated shared libraries and other build output outside the source
  tree.

- [x] Compare case setup hooks with the current WebDAV server and list missing
  server controls before editing.
- [x] Add a regression test for process-group reuse after the leader exits.
  Run it and confirm it fails on a permission error:
  ```sh
  cd tests/contract
  python3 -m unittest \\
    test_harness.HarnessTests.test_reused_group_id_after_exit
  ```
  Expected: the test reports `PermissionError` before the fix.
- [x] Add focused server tests for TLS, SEARCH, version state, lock state, and
  per-resource PROPFIND failures.
- [x] Run the WebDAV server tests and confirm the new tests detect missing
  behavior:
  ```sh
  python3 -m unittest discover -s tests/contract \
    -p 'test_webdav_server.py' -v
  ```
  Expected: new tests fail for missing server behavior, with no import errors.
- [x] Handle a permission error from a process group only after its leader has
  exited. Run the regression and harness tests:
  ```sh
  cd tests/contract
  python3 -m unittest \\
    test_harness.HarnessTests.test_reused_group_id_after_exit
  python3 -m unittest discover -s . -p 'test_harness.py' -v
  ```
  Expected: the regression passes, and all harness tests pass.
- [x] Add the server controls, TLS setup, helper programs, and preload-library
  setup needed by cases.
- [x] Run the WebDAV server tests:
  ```sh
  python3 -m unittest discover -s tests/contract \
    -p 'test_webdav_server.py' -v
  ```
  Expected: all WebDAV server tests pass. Run the focused contract cases after
  Task 3 adds them.

### Task 3: Merge the full case list and expected outputs

**Files:**
- Modify: `tests/contract/cases.py`
- Add or modify: `tests/contract/fixtures/`
- Modify: `tests/contract/INTERFACE.md`
- Modify: `tests/contract/README.md`

**Interfaces:**
- Use `/tmp/cadaver-task9-contract.8qP30n/tests` as the source for the
  136-case Phase 5 snapshot.
- Use `/tmp/cadaver-phase5/c-source-task7/tests/contract/fixtures` only to fill
  required files omitted from Task 9. Never replace a current fixture.
- Preserve current definitions for overlapping case IDs where they contain
  migration-specific behavior. Add each missing case ID once.
- Preserve implementation-specific fixture lookup and the current fixture
  path mapping.

- [x] Compare the case IDs and fixture trees. Record overlaps and missing
  files before copying.
- [x] Merge the 102 missing case definitions and required fixture files without
  replacing current fixtures or Rust overrides.
- [x] Add Rust-specific fixture overrides only for observed Rust identity or
  behavior differences. Do not use fixture-update mode.
- [x] Update the interface and suite documentation with the added coverage.
- [x] Confirm the registered list has 136 unique cases, with 136 selected for
  readline and 135 for no-readline.
  Expected: the full list has no duplicate IDs, and profile selection returns
  exactly 136 and 135 cases.

### Task 4: Verify normal test and coverage commands use the full suite

**Files:**
- Verify: `Makefile`, `tests/contract/run_matrix.py`,
  `tests/contract/run_full.py`
- Do not add matrix or Make wiring tests.

- [ ] Run `python3 -m unittest discover -s tests/contract -p 'test_*.py'`.
  Expected: all contract Python tests pass.
- [ ] Run `python3 -m py_compile tests/contract/*.py
  tests/contract/helpers/*.py`.
  Expected: Python compilation exits successfully.
- [ ] Run `make test-contract` with a fresh `CONTRACT_OUTPUT_DIR` and confirm
  Rust passes all 136 and 135 selected cases.
  Expected: both Rust profile summaries have zero failures and timeouts.
- [ ] Run `make test-contract-c` and inspect that all selected C cases are
  attempted. Record any visible mismatches.
  Expected: each profile attempts 136 or 135 cases. C mismatches remain visible.
- [ ] Run `make test-contract-matrix` and confirm each target selects and
  attempts 136 or 135 cases, with no timeouts. Rust passes all cases. Keep C
  mismatches visible.
  Expected: all four target/profile pairs attempt the full selection. Rust has
  no failures or timeouts. C differences are reported.
- [ ] Run `make test-full` with a fresh output directory and confirm coverage
  profiles include every selected Rust contract case.
  Expected: all selected Rust cases pass, and both merged HTML reports exist.
- [ ] Run `cargo fmt --all -- --check` if Rust source changed, then run
  `git diff --check` and inspect the final diff for unrelated changes.
