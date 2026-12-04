# Phase 5: Verification and Adjustments Implementation Plan

> **For agentic workers:** Use `rust-best-practices`, `rust-hardening`, and
> `rust-review` before reviewing or changing Rust code. Use a read-only security
> review and test-driven development for any fixes. Steps use checkbox syntax.

**Goal:** Measure Rust contract and unit-test coverage, review the Rust
implementation for best-practice and security issues, fix supported findings,
and report coverage again.

**Architecture:** Establish separate baseline coverage for the CLI contract
suite and Rust tests in readline and no-readline profiles. Run independent
reviews, fix confirmed issues with tests, then repeat the same measurements.

**Tech Stack:** Rust 1.100, Cargo, `cargo-llvm-cov` and matching LLVM tools,
the Python CLI contract runner, Bookworm fixtures, and the Rust Trixie
container.

**Spec:** `docs/superpowers/plans/2026-11-16-rust-port.md` and its global
constraints.

## Global Constraints

- Work in the root checkout on `rust-port`.
- Build and run Rust in `rust:1.100-trixie`. Keep the C fixtures and contract
  oracle unchanged.
- Use the complete 136-case contract snapshot from Phase 4. Verify the snapshot
  includes the approved glob-content comparison and edit-temp failure helper.
  If it is missing, make a temporary copy from the read-only contract
  worktree. Do not modify `.worktrees/task7-properties-locks`.
- Run contract cases serially because they share port `18080` and
  `/tmp/cadaver-contract`. Keep each test run below two minutes. Split longer
  suites into serial batches.
- Keep readline and no-readline builds and coverage data separate. Report
  contract case results and Rust source coverage for each profile.
- Preserve the existing untracked `target/` directory. Put new build, coverage,
  and report output under `/tmp/cadaver-phase5/`.
- Do not touch `.pi/`. Do not push. Do not add AI co-authors.
- Do not add production hooks only to increase coverage. Fix only supported
  review findings and preserve the approved CLI contract.

## Coverage Measures

- For contract runs, report case counts and pass counts, plus Rust source line,
  region, and function coverage from the instrumented CLI binary.
- For Rust tests, report test counts and pass counts, plus the same source
  coverage measures from Rust unit and integration tests.
- Report readline and no-readline results separately. Compare baseline and
  final figures. Do not combine profile percentages when the source set differs.
- Do not report Python harness coverage as Rust code coverage. Do not use branch
  coverage unless the LLVM tools in Trixie support it reliably.
- Use the same instrumented toolchain and source filters for baseline and final
  reports. Keep coverage reports and raw profiles in `/tmp/cadaver-phase5/`.

## Task 1: Measure baseline contract coverage

**Files:** No repository files should change. Read the Phase 4 contract snapshot
and keep outputs under `/tmp/cadaver-phase5/`.

- [x] Verify `rust:1.100-trixie`, the Bookworm fixture source, the Phase 4
  contract snapshot, and the current `rust-port` revision. Confirm the snapshot
  contains 136 cases and the approved final harness changes.
- [x] Install or enable `llvm-tools-preview` and `cargo-llvm-cov` inside the
  Rust container if they are unavailable. Keep the tools and their files outside
  the repository.
- [x] For each profile, set an external `CARGO_TARGET_DIR`, export the
  environment from `cargo llvm-cov show-env --sh`, and build the `cadaver`
  binary with that profile's features. Set a separate `LLVM_PROFILE_FILE` when
  the Bookworm runner invokes the binary.
- [x] Build separate coverage-instrumented readline and no-readline binaries
  in Trixie using external target directories. Run the Python contract runner
  in Bookworm through the existing wrapper for each Trixie binary. Pass a
  profile-specific `LLVM_PROFILE_FILE` through the wrapper.
- [x] Run all 136 readline cases and all 135 no-readline cases serially. Use
  bounded batches, keep each run under two minutes, and do not update fixtures.
- [x] Run the contract Python unit suite in Bookworm and record its test count
  and result separately from Rust source coverage.
- [x] Merge each profile's raw LLVM data with `llvm-profdata merge`, then run
  `llvm-cov report` against that profile's instrumented `cadaver` binary.
  Report line, region, and function coverage for project Rust source. Record
  case totals, pass totals, commands, tool versions, and report paths.

## Task 2: Measure baseline Rust test coverage

**Files:** No repository files should change. Keep separate reports for each
profile under `/tmp/cadaver-phase5/`.

- [x] Run all Rust unit and integration tests with readline coverage enabled
  under Rust 1.100 Trixie.
- [x] Run all Rust unit and integration tests with default features disabled
  under Rust 1.100 Trixie.
- [x] Use `cargo llvm-cov test --all-targets` for each profile and export text
  or JSON reports. Exclude `tests/` files from application-source totals. If a
  test command exceeds two minutes, split it by test target and merge its
  profiles before reporting.
- [x] Record test totals, passed totals, line, region, and function coverage,
  commands, tool versions, and report paths. Filter the report to project Rust
  source and use the same filter for final coverage.
- [x] Run the contract Python unit suite in Bookworm again after any
  harness-related fix. Record its result separately from Rust source coverage.

Run the tracked contract-harness unit tests in Bookworm with:

```sh
python3 -m unittest discover -s tests/contract -p 'test_*.py' -v
```

Example profile commands:

```sh
cargo llvm-cov test --all-targets --features readline --text \
  --output-path /tmp/cadaver-phase5/unit-readline.txt
cargo llvm-cov test --all-targets --no-default-features --text \
  --output-path /tmp/cadaver-phase5/unit-no-readline.txt
```

## Task 3: Run fresh Rust reviews

**Files:** Read-only review of project-owned Rust source, tests, and
`Cargo.toml`. Review reports go under `/tmp/cadaver-phase5/`.

- [x] Run a fresh-context Rust best-practices review across the full Rust
  project. Check Rust 2024 and MSRV 1.100, API and type design, error handling,
  readability, and test quality. Use the baseline formatting, Clippy, test, and
  docs results as review inputs, rerunning any check that is missing.
- [x] Run a separate fresh-context security review across the Rust project.
  Check input validation, panics, arithmetic, unsafe code, file and path races,
  temporary files, process launching, terminal output, WebDAV parsing,
  authentication, TLS, and dependency feature choices.
- [x] Require each actionable finding to name its priority, exact file and line,
  violated rule, concrete failure or risk, and a suggested repair.
- [x] Compare both reviews against existing decisions in the Phase 4 plan and
  progress ledger. Treat known, accepted compatibility limits as recorded
  exceptions, not new findings.

## Task 4: Fix supported review findings

**Files:** Change only Rust implementation and tests needed to fix confirmed
findings. Update the Rust port plan or progress ledger with relevant decisions.

- [x] For each actionable finding, add or extend a regression test and verify
  it fails for the reported behavior before changing implementation code.
- [x] Fix the finding without changing the C fixtures or broadening harness
  normalization. Preserve project-owned Rust as unsafe-free.
- [x] Run focused checks in both profiles after each fix. Re-review each fix in
  a clean context and record any accepted limitation.
- [x] Keep each completed repair task separately testable and commit its code
  and tests together. Do not push.

## Task 5: Rerun checks and collect final coverage

**Files:** No planned coverage or fixture changes. Save final reports under
`/tmp/cadaver-phase5/final/`.

- [x] Run `cargo fmt --check`, all-target Clippy with `-D warnings`, all Rust
  tests, and docs checks in both profiles. Keep each test command under two
  minutes.
- [x] Rerun all 136 readline and 135 no-readline contract cases serially in
  bounded batches. Confirm the fixtures were not changed.
- [x] Rerun contract Python unit tests and rebuild or rerun coverage
  instrumentation using the same toolchain, features, and source filters as the
  baseline.
- [x] Report final contract case counts and Rust line, region, and function
  coverage for the contract runs and Rust tests, separately by profile.
- [x] Compare final coverage to baseline and explain any changes. List review
  findings, fixes, commits, checks, report paths, and any remaining risks.

## Result Format

The final report will include baseline and final contract coverage, baseline and
final Rust-test coverage, case and test totals, profile-specific percentages,
review findings and fixes, verification commands, and remaining limitations.
