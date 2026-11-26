# Expanded Contract Suite Design

## Intent

Bring the full Phase 5 contract suite into `cadaver-rs` so the repository's
normal contract and coverage commands run those cases from the checked-in
suite. The current local suite has 34 cases. The Phase 5 snapshot has 136
readline cases and 135 no-readline cases.

## Goals

- Use the existing `tests/contract` runner and case list as the single source
  for C and Rust contract runs.
- Bring over the missing case definitions, fixtures, helper programs, and
  server behavior needed to execute them.
- Keep readline-only cases out of the no-readline run.
- Preserve current Rust-specific fixtures, client selection, prompt-paced PTY
  input, timeouts, and process cleanup.
- Make `make test-contract`, `make test-contract-c`,
  `make test-contract-matrix`, and `make test-full` use the expanded case list.
- Run every selected case and keep C/Rust output differences visible.

## Non-goals

- Change the original `notroj/cadaver` checkout or the pinned C submodule.
- Replace the current runner with the older Phase 5 runner.
- Add tests for Make target wiring or the matrix runner.
- Update fixtures automatically during normal test runs.

## Approaches

1. **Extend the current shared suite. Chosen.** Add the missing case data and
   support to the existing case model, runner, server, helpers, and fixtures.
   Existing targets then run the same expanded suite. This keeps one source of
   truth and preserves the current Rust-specific handling.
2. **Keep the Phase 5 snapshot as a second suite.** This avoids adapting the
   cases, but duplicates runners and fixtures. The existing suite could still
   omit the cases, and the two copies could drift.
3. **Replace the current runner with the Phase 5 runner.** This reuses the old
   implementation, but would discard current C/Rust fixture selection and PTY
   fixes. It risks losing changes made during the repository migration.

## Design

Use the Phase 5 snapshot as the source for the missing cases and their expected
outputs. Extend the current `Case` model and runner for its additional needs,
including profile selection, interactive input and signals, TLS files, resource
limits, and terminal settings. Bring over the related WebDAV server behavior
and helper programs. Merge fixture files without replacing current fixtures or
Rust-specific overrides for existing cases.

The current `run.py` remains responsible for target selection and fixture
comparison. The matrix keeps C and Rust results separate. C mismatches against
the pinned older C submodule remain visible, and the runner still attempts all
selected cases. Coverage runs collect profiles from the expanded Rust suite.

The Phase 5 profile counts are the selection counts for every target: 136
cases with readline and 135 without it. A case marked readline-only is selected
only for the readline profile. Rust must pass all selected cases. C must attempt
them all, but may report visible mismatches against the pinned older C source.

## Constraints

Preserve unrelated working-tree changes and `tests/contract/__pycache__/`.
Keep C builds in a temporary copy. Do not change the original C checkout or
push changes. Do not rewrite fixtures to hide output differences.

## Verification

- Run the Python contract test suite and Python compilation checks.
- Run `make test-contract` and confirm 136/136 and 135/135 Rust cases pass.
- Run `make test-contract-matrix` and confirm each target selects 136 readline
  cases or 135 no-readline cases, attempts all of them, and has no timeouts.
  Rust must pass every case. Report C mismatches without hiding them.
- Run `make test-full` and confirm coverage collection includes all selected
  Rust contract cases for both profiles.
- Run `cargo fmt --all -- --check` only if Rust source changes are needed.
