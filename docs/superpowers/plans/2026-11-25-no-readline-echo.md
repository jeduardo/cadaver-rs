# macOS no-readline contract fixtures

**Goal:** Keep Linux fixtures unchanged and preserve the exact macOS PTY output
from both C and Rust without hiding C/Rust differences.

**Architecture:** Fixture lookup checks Rust platform fixtures, Rust profile
fixtures, shared platform fixtures, profile fixtures, and common fixtures in
that order. C updates on macOS create a shared platform fixture when output
differs from its profile or common baseline. Rust platform fixture updates are
explicit and remain under the Rust fixture tree.

**Spec:** `docs/superpowers/specs/2026-11-25-no-readline-echo-design.md`

## Constraints

- Do not change application terminal modes to address PTY echo shared by C and
  Rust.
- Keep Linux fixtures unchanged.
- Keep C mismatches visible. Capture C output where the case completes.
- Preserve Rust identity in Rust-specific fixtures.
- Do not modify the original C checkout or its submodule.
- Use `/usr/bin/true` on macOS and `/bin/true` on Linux for no-change editor
  cases, preserving the existing Linux fixtures.
- Do not normalize `^D`, backspaces, or broad readline output.

## Task 1: Add platform-specific fixture handling

**Files:** `tests/contract/run.py`, `tests/contract/test_contract.py`,
`tests/contract/README.md`

1. Add failing tests for shared macOS fixture lookup, Rust macOS fixture
   precedence, and platform-scoped Rust fixture updates.
2. Add failing tests that C fixture updates on macOS write a platform fixture
   when output differs from the shared/profile baseline and remove a stale
   platform override when output matches the baseline.
3. Implement fixture lookup and update behavior. Keep implementation-specific
   fixtures ahead of shared platform fixtures. Require
   `--update-platform-fixtures` to write a Rust-only platform fixture.
4. Run focused fixture tests and the contract harness unit tests.

## Task 2: Capture platform fixtures and correct Rust-specific fixtures

**Files:** `tests/contract/cases.py`, `tests/contract/fixtures/`

1. Use `/usr/bin/true` on macOS and `/bin/true` on Linux for both no-change
   editor cases. Capture C macOS fixtures for both profiles, leaving Linux
   fixtures unchanged.
2. Capture C no-readline output for `auth-abort-username` and
   `auth-abort-password` into macOS platform fixtures. Leave shared Linux
   fixtures unchanged.
3. Keep C timeouts for `auth-username-too-long` and
   `auth-password-too-long` visible. The no-readline C client waits for another
   credential prompt in both cases.
4. Capture Rust's macOS output for the four auth cases into Rust-only platform
   fixtures where it differs from C. This keeps the different Ctrl-D echo order
   and Rust's overlong-credential behavior exact.
5. Keep the Rust no-readline `invalid-native-character` fixture aligned with
   verified output, including `cadaver-rs` identity.
6. Run the four auth cases, `auth-prompt`, `auth-retry`, and
   `invalid-native-character` against Rust in no-readline mode. Run both editor
   cases against C in both profiles and Rust in both profiles. Report Rustyline
   redraw mismatches without updating their fixtures.

## Task 3: Verify the no-readline profile

- Run `python3 -m unittest discover -s tests/contract`.
- Run all 135 Rust no-readline contract cases.
- Run `cargo fmt --all -- --check`.
- Run `cargo build --all-targets --all-features` and
  `cargo clippy --all-targets --all-features -- -D warnings`.
- Run `cargo test --all-features` and `cargo test --no-default-features`.

Report remaining C case mismatches and any other failures without changing
unrelated fixtures. Do not change Rustyline redraw fixtures.
