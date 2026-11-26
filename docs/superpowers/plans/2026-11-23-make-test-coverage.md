# Make test and coverage targets Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use
> superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use
> checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add consistent Make targets for Rust tests and contract checks, with
optional coverage and a full run that merges coverage by feature profile.

**Architecture:** Make owns test and build commands. Rust coverage uses
`cargo-llvm-cov`; a small Python helper merges raw profiles and creates LLVM
reports. `test-full` runs both suites and then merges coverage separately for
readline and no-readline.

**Tech Stack:** GNU Make, Cargo, `cargo-llvm-cov`, Rust `llvm-tools`, Python 3,
`unittest`, and the existing contract runner.

**Spec:** `docs/superpowers/specs/2026-11-23-make-test-coverage-design.md`

## Global Constraints

- `make test` runs Rust unit and integration tests with and without readline.
- `make test-contract` builds and tests Rust readline and no-readline profiles.
- `COVERAGE=1` enables Rust source coverage for `test` and `test-contract`.
- `COVERAGE_DIR` defaults to `$(CONTRACT_OUTPUT_DIR)/coverage`.
- `make test-full` runs both Rust test targets with coverage, merges their
  coverage data, and reports each readline profile separately.
- Do not measure Python harness or C client source coverage.
- Do not combine readline and no-readline coverage into one report.
- Do not hide contract differences or update fixtures.
- Coverage output stays outside the checkout.
- Preserve all existing uncommitted files and the C submodule.

## Review Focus

- A failed unit run must not prevent the no-readline unit run, contract runs,
  or coverage merging.
- A failed contract run must still leave raw profiles for aggregation.
- Missing or invalid raw profiles must yield a clear nonzero result.
- Paths with spaces must work in Make variables and LLVM tool arguments.
- Readline and no-readline profiles must never enter the same merge command.

---

### Task 1: Add consistent Rust test target names

**Files:**
- Modify: `Makefile`
- Modify: `README.md`
- Modify: `AGENTS.md`

**Interfaces:**
- Produces public targets `test`, `test-contract`, `test-contract-c`, and
  `test-contract-matrix`.
- `test` runs Cargo tests for default and no-default features, and continues
  to the second profile if the first fails.
- `test-contract` replaces `contract` and tests both Rust profiles.
- C builds and the matrix runner keep their existing behavior.

- [x] **Step 1: Inspect the existing target commands**

  Run `make -n contract`, `make -n contract-c`, and
  `make -n contract-matrix` to confirm the current build and runner steps.

- [x] **Step 2: Add the test targets and rename public contract targets**

  Keep the existing binary output paths and runner arguments. Use separate
  target directories for the two Rust unit-test feature profiles. Update the
  README and repository guide without removing existing user edits.

- [x] **Step 3: Inspect the updated target commands**

  Run `make -n test`, `make -n test-contract`, `make -n test-contract-c`, and
  `make -n test-contract-matrix`. Confirm each target uses the expected
  profiles and binaries.

### Task 2: Add raw coverage merging and reports

**Files:**
- Create: `tests/contract/coverage.py`
- Test: `tests/contract/test_coverage.py`

**Interfaces:**
- The helper accepts repeated raw-profile directories, an instrumented client
  binary, `llvm-profdata`, `llvm-cov`, and an output directory.
- It creates a merged `.profdata` file, a text summary, and an HTML report.
- It filters reports to project-owned Rust files under `src/`.

- [x] **Step 1: Add failing coverage helper tests**

  Test merging profiles from two input directories, rejecting empty inputs,
  passing paths with spaces safely, creating report commands per profile, and
  returning failure when either LLVM tool fails.

- [x] **Step 2: Run the focused tests and confirm they fail**

  Run `python3 -m unittest discover -s tests/contract -p
  'test_coverage.py' -v`. Expected: tests fail because the coverage helper
  does not exist.

- [x] **Step 3: Implement the coverage helper**

  Discover `*.profraw` files in the supplied directories, write an LLVM
  profile input list, run `llvm-profdata merge`, then run `llvm-cov report`
  and `llvm-cov show --format=html`. Propagate tool failures and reject a
  merge with no raw files.

- [x] **Step 4: Run the focused tests and confirm they pass**

  Run `python3 -m unittest discover -s tests/contract -p
  'test_coverage.py' -v`.

### Task 3: Wire coverage options and the full test target

**Files:**
- Modify: `Makefile`
- Modify: `README.md`
- Modify: `AGENTS.md`

**Interfaces:**
- `COVERAGE=1` enables coverage for `test` and `test-contract`.
- Coverage contract runs invoke the existing `run.py` once per profile and
  set a separate `LLVM_PROFILE_FILE` for each run.
- `COVERAGE_DIR` sets all raw profile and report paths.
- `test-full` runs both suites with coverage and merges unit and contract data
  separately for each feature profile.
- `LLVM_PROFDATA` and `LLVM_COV` can override the LLVM tool paths.

- [x] **Step 1: Add coverage recipes and `test-full`**

  Store unit and contract raw profiles under separate coverage subdirectories.
  Run the contract harness once per profile in coverage mode. Run both suites
  and attempt both profile merges when an earlier command fails. Return
  nonzero if any suite or merge fails.

- [x] **Step 2: Update user documentation**

  Document the renamed Make targets, coverage prerequisites, `COVERAGE=1`,
  `COVERAGE_DIR`, and report paths. Keep the Python helper suite separate.

- [x] **Step 3: Inspect normal and coverage command paths**

  Run `make -n` for all public targets with default and space-containing
  output paths. Confirm normal targets do not require coverage tools and
  coverage targets keep the profiles separate.

### Task 4: Verify the complete workflow

**Files:** No planned changes.

- [x] **Step 1: Run Python contract helper tests**

  Run `python3 -m unittest discover -s tests/contract -p 'test_*.py' -v`.
  Record any known C profile build skip separately.

- [x] **Step 2: Run Rust unit and contract coverage**

  Run `make test-full COVERAGE_DIR="/tmp/cadaver-rs-test-full"`.
  Confirm unit tests run for both feature profiles, contract results remain
  visible, and merged reports are created separately for readline and
  no-readline. The target may return nonzero because existing contract
  differences are expected.

- [x] **Step 3: Check target naming, formatting, and repository state**

  Run `git diff --check`, the 80-column checks, all public Make dry runs, and
  the coverage helper tests. Confirm the C submodule and pre-existing
  `__pycache__` files are unchanged.
