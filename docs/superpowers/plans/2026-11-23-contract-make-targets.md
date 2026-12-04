# Contract Test Make Targets Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use
> superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use
> checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add Make targets that build clients and run the contract tests.

**Architecture:** Keep `run_matrix.py` build-free. It accepts prebuilt client
binaries, selects the requested implementations, runs the cases, and writes
logs and summaries. The Makefile builds the selected clients before invoking
it.

**Tech Stack:** Python 3 `unittest`, GNU Make, Cargo, and Autotools.

**Spec:** `docs/superpowers/specs/2026-11-23-contract-make-targets-design.md`

## Global Constraints

- Do not change the original C checkout or the pinned C submodule.
- Do not change contract fixtures or update them during normal test runs.
- Keep the Python runner default selecting both clients.
- Keep all client builds in Make targets or the existing C build helper.
- Preserve matrix timeouts, logs, summaries, and exit statuses.
- Wrap Markdown lines at 80 columns.
- Do not push.

## Review Focus

- An omitted selector must run all four supplied binaries. Test
  `test_default_selects_both_implementations`.
- Rust selection must require and run only the two Rust binaries. Test
  `test_rust_selection_runs_only_rust`.
- C selection must require and run only the two C binaries. Test
  `test_c_selection_runs_only_c`.
- A missing selected binary must fail before running any cases. Test
  `test_missing_selected_binary_is_rejected`.
- A failed contract target must make the matrix return nonzero. Test
  `test_failed_target_returns_nonzero`.
- Every profile summary must report its process exit status. Test
  `test_matrix_summary_reports_target_exit_status`.

---

### Task 1: Make the matrix runner build-free

**Files:**
- Modify: `tests/contract/run_matrix.py`
- Test: `tests/contract/test_run_matrix.py`

**Interfaces:**
- Add `--implementation` with choices `c`, `rust`, and `both`, defaulting to
  `both`.
- Add `--c-readline-binary`, `--c-no-readline-binary`,
  `--rust-readline-binary`, and `--rust-no-readline-binary`.
- Require only the binary paths for selected implementations.

- [x] **Step 1: Write runner tests**

Use temporary binary paths and mock `run_target`. Assert the default runs all
four supplied binaries, each selection runs its two profile binaries, a missing
selected path is rejected, and a failed target returns nonzero. The runner
must not import or call build functions.

- [x] **Step 2: Run the focused tests and confirm they fail**

Run: `python3 -m unittest discover -s tests/contract -p 'test_run_matrix.py' -v`
Expected: the new selector tests fail because the binary arguments and selector
are not implemented.

- [x] **Step 3: Remove builds and run supplied binaries**

Remove build helpers and the `build_profiles` import from `run_matrix.py`. Parse
the implementation selector and binary paths, reject missing selected paths,
and pass the supplied binaries to `run_target`. Keep profile order, log names,
summary output, timeout, and exit-status behavior.

- [x] **Step 4: Run the focused tests**

Run: `python3 -m unittest discover -s tests/contract -p 'test_run_matrix.py' -v`
Expected: all runner tests pass.

---

### Task 2: Add Make targets for builds and contract runs

**Files:**
- Create: `Makefile`
- Modify: `README.md`
- Modify: `AGENTS.md`

**Interfaces:**
- `make contract`: build and test Rust with and without readline.
- `make contract-c`: build and test C with and without readline.
- `make contract-matrix`: build and test both clients in both profiles.
- `CONTRACT_OUTPUT_DIR` defaults to `/tmp/cadaver-rs-contract` and can be
  overridden by the caller.

- [x] **Step 1: Add Make targets**

Add phony build targets for Rust and C profiles. Build Rust into separate
readline and no-readline target directories. Use
`tests/contract/build_profiles.py` to build C profiles. Make each public
contract target depend on the required builds, then invoke `run_matrix.py` with
the corresponding prebuilt binary paths and implementation selector. Quote
output paths so spaces remain within one argument.

- [x] **Step 2: Update contract test documentation**

Document the three Make commands and the configurable output directory in
`README.md`. State that `make contract` builds only Rust and does not require
the C submodule. State that `make contract-c` and `make contract-matrix`
require the initialized C submodule and C build tools. Explain that the Python
runner only tests supplied binaries. Replace the obsolete direct matrix command
in `AGENTS.md` with the Make targets.

- [x] **Step 3: Check the rendered Make commands**

Run `make -n` for all three targets, including with a `CONTRACT_OUTPUT_DIR`
value that contains spaces. Expected: each target builds the required binaries
before passing their paths to the test runner.

---

### Task 3: Run contract helper and formatting checks

**Files:**
- Verify: `tests/contract/`
- Verify: `README.md`
- Verify: `AGENTS.md`
- Verify: `Makefile`

- [x] **Step 1: Run the focused Python runner tests**

Run: `python3 -m unittest discover -s tests/contract -p 'test_run_matrix.py' -v`
Expected: all runner tests pass.

- [x] **Step 2: Run the full Python helper suite**

Run: `python3 -m unittest discover -s tests/contract -v`
Expected: all tests pass, with any existing platform-dependent skip retained.
The suite includes an integration test for C profile builds.

- [x] **Step 3: Check README wrapping and whitespace**

Run `git diff --check` and an 80-column check for `README.md` and the new
design or plan files. Expected: no whitespace errors or overlong prose lines.

- [x] **Step 4: Run the Rust-only Make target**

Run: `make contract`
Expected: it builds and runs both Rust profiles without invoking a C build. The
target may exit nonzero for existing visible contract mismatches. Confirm there
are no timeouts and that the output includes both Rust profile summaries.

- [x] **Step 5: Confirm the final diff scope**

Run `git status --short` and `git diff --stat`. Expected: only the matrix
runner, its unit tests, the Makefile, README, repository guide, and design and
plan documents are changed. The C submodule remains untouched.

---

### Task 4: Report each profile's process exit status

**Files:**
- Modify: `tests/contract/run_matrix.py`
- Test: `tests/contract/test_run_matrix.py`

**Interface:**
- Include `exit=<status>` on each final matrix profile summary line.

- [x] **Step 1: Write an exit-status summary test**

Add `test_matrix_summary_reports_target_exit_status`. Use mocked target results
to make one profile return exit code 1, capture matrix output, and assert its
profile summary includes `exit=1`.

- [x] **Step 2: Run the focused tests and confirm they fail**

Run: `python3 -m unittest discover -s tests/contract -p 'test_run_matrix.py' -v`
Expected: the new test fails because the profile summary omits the exit status.

- [x] **Step 3: Add the exit status to each profile summary**

Print each `TargetResult.exit_code` with its profile's pass, fail, and timeout
counts. Keep the overall return value unchanged.

- [x] **Step 4: Run the focused tests**

Run: `python3 -m unittest discover -s tests/contract -p 'test_run_matrix.py' -v`
Expected: all runner tests pass.
