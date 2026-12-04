# CI Cargo Caching Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use
> superpowers:executing-plans to implement this plan task-by-task. Steps use
> checkbox (`- [ ]`) syntax for tracking.

**Goal:** Cache Cargo downloads and dependency builds without caching
per-run contract or coverage data.

**Architecture:** Use `Swatinem/rust-cache@v2` after Rust setup in both CI
jobs. Move Cargo target directories under workspace `target/ci`, while keeping
logs, temporary workspaces, and coverage data under `runner.temp`.

**Tech Stack:** GitHub Actions, Rust and Cargo, Make, Python unittest.

**Spec:** `docs/superpowers/specs/2026-12-03-ci-cargo-caching-design.md`

## Global Constraints

- Preserve the distinct readline, no-readline, and coverage target directories.
- Keep raw `.profraw` files and all reports under `runner.temp`.
- Keep the contract path aliases unchanged.
- Do not change the test suite or coverage reports.

## Review Focus

- A Makefile path change sends logs or profiles into the cache. Assert that
  these remain under `CONTRACT_OUTPUT_DIR` and `COVERAGE_DIR`.
- Readline and no-readline builds share a target directory. Assert that their
  dry-run Cargo commands use distinct paths.
- A CI job omits caching or sets it up before Rust. Check both job sections
  place `rust-cache` after toolchain setup.
- Coverage data is restored from a prior run. Keep `COVERAGE_DIR` under
  `runner.temp` and do not cache it.

---

### Task 1: Cache Rust dependencies and build targets in CI

**Files:**
- Modify: `Makefile`
- Modify: `.github/workflows/ci.yml`
- Modify: `tests/contract/run_full.py`
- Modify: `tests/contract/test_coverage.py`
- Create: `tests/contract/test_ci_caching.py`

**Interfaces:**
- `RUST_TARGET_DIR` selects Cargo build output and defaults to
  `target/ci`.
- `CONTRACT_OUTPUT_DIR` and `COVERAGE_DIR` continue to select run-specific
  outputs.

- [x] **Step 1: Write tests for target and temporary output paths**

Add `test_makefile_uses_separate_target_and_run_output_paths` to execute
`make -n` with a literal `RUST_TARGET_DIR` and `CONTRACT_OUTPUT_DIR`. Assert
that readline and no-readline Cargo commands use distinct paths under the
selected target root, and that logs and raw coverage profile paths remain under
the selected output roots.

Add `test_full_run_merges_profiles_from_rust_target_dir` in
`test_coverage.py` to verify that unit profiles and contract binaries come
from the Rust target root while raw profiles and reports remain in the
coverage directory.

Add `test_ci_caches_rust_in_both_build_jobs` to check that both `test` and
`coverage` jobs use `Swatinem/rust-cache@v2` after their Rust setup step, and
that the coverage job keeps its `CONTRACT_OUTPUT_DIR` under `runner.temp`.

- [x] **Step 2: Run the new tests and confirm they fail**

Run: `python3 -m unittest discover -s tests/contract -p test_ci_caching.py -v`
Expected: FAIL because the Makefile has no `RUST_TARGET_DIR` and CI has no
Rust cache step.

- [x] **Step 3: Separate Cargo targets from run outputs**

Set `RUST_TARGET_DIR ?= target/ci` in `Makefile`. Derive normal, test, and
coverage Cargo target paths from it. Pass the target root to `run_full.py`, and
have it read unit profiles and contract binaries from that root. Leave raw
profiles and reports under `COVERAGE_DIR`, and logs under `CONTRACT_OUTPUT_DIR`.

- [x] **Step 4: Add Rust dependency caching to CI**

Add `Swatinem/rust-cache@v2` after Rust setup in both jobs. Set
`RUST_TARGET_DIR` to `${{ github.workspace }}/target/ci` in each job. Keep
`CONTRACT_OUTPUT_DIR` under `${{ runner.temp }}`. Leave cache keys separate by
job and platform.

- [x] **Step 5: Run focused and full checks**

Run the new Python test, all Python helper suites listed in `ci.yml`,
`make test`, `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D
warnings`, and `actionlint .github/workflows/ci.yml`.

Expected: all commands pass. Inspect `make -n COVERAGE=1 test` and
`make -n COVERAGE=1 test-contract` to confirm Cargo outputs are under the
workspace target root and profile data and reports remain under the coverage
output directory.

- [x] **Step 6: Commit the caching change**

The cache setup and coverage merge correction were committed separately.
