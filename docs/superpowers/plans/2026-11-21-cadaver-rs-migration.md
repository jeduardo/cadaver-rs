# cadaver-rs Repository Migration Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use
> superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use
> checkbox syntax for tracking.

**Goal:** Create a separate Rust client repository with a fresh history, a C
upstream submodule, a dual-implementation contract harness, and a user guide.

**Architecture:** The new `main` branch starts from a new root commit with the C
repository as a submodule at `upstream/cadaver`. Recreate only the 41 project
commits after the selected upstream baseline, preserving their metadata and
order. Keep Rust code and shared tests at the repository root. Build C from the
submodule and Rust with Cargo.

**Tech Stack:** Git, Git submodules, Rust 2024, Cargo, Python 3, Autoconf, and
Make.

**Spec:** `docs/superpowers/specs/2026-11-21-cadaver-rs-migration.md`

## Global Constraints

- Do not import upstream C commits into the `cadaver-rs` history.
- Recreate the 41 commits after `86572ccd422180f1926563c1f7e87027817543f5` in
  order, preserving messages, authors, author dates, committer identities, and
  committer dates. New commit hashes are expected.
- Pin `https://github.com/notroj/cadaver.git` at the selected commit under
  `upstream/cadaver`.
- Do not edit the original `notroj/cadaver` checkout or push to either remote.
- Name the Rust package and executable `cadaver-rs`. Keep `.cadaverrc`,
  `.cadaver-locks`, and the WebDAV namespace unchanged.
- The Rust CLI and root README must not identify the Rust client as Neon-based.
  Preserve the C submodule's source and output.
- Run every contract case for both implementations and both readline profiles.
  Report differences instead of masking them in shared fixtures.

## Review Focus

- A rewritten history must not include upstream C commits as ancestors. Verify
  the commit count, order, messages, identities, and dates against the source
  range.
- The new root must not duplicate upstream C implementation files outside
  the submodule. Keep the contract test helper
  `tests/contract/helpers/fail-edit-temp-create.c`.
- The project changed `m4/readline.m4`. Keep the baseline file only to replay
  that commit. Move the change to a test-only patch if the pinned C build needs
  it, then remove the root copy.
- Rust identity changes must not alter `.cadaverrc`, `.cadaver-locks`, or the
  WebDAV namespace.
- Fixture overrides must distinguish output identity from behavior differences.
  Keep C mismatches visible in the matrix report.

---

### Task 1: Create the fresh repository history

**Files:**
- Create: `.gitmodules`
- Create: `upstream/cadaver` submodule entry
- Create: root `.gitignore` and `m4/readline.m4` baseline blobs needed to apply
  the project commit patches
- Import: all 41 commits from `origin/master..rust-port`

**Interfaces:**
- Source range: the 41 linear commits from
  `86572ccd422180f1926563c1f7e87027817543f5` through `8e8ccbd` in the original
  checkout.
- Submodule: `upstream/cadaver` at
  `86572ccd422180f1926563c1f7e87027817543f5`.

- [x] Verify the source range contains 41 commits and no merge commits.
- [x] Generate one patch per source commit outside both repositories. Record
  each source hash, message, author identity and date, and committer identity
  and date in a temporary manifest.
- [x] Create the new root commit on `main` with the pinned submodule and only
  the baseline files required to apply the project patches. Do not copy the C
  source tree into the root.
- [x] Apply the 41 patches in order with `git am --keep-cr`. Set committer
  identity and date from the manifest. Preserve each original message and
  author metadata.
- [x] Compare the recreated commits with the manifest. Confirm all 41 appear in
  order, their author and committer dates match, and the C upstream commit is
  not an ancestor in the new repository.

**Verification:**

```sh
git rev-list --count main
git log --format='%h %an <%ae> %aI %cn <%ce> %cI %s' -42 main
git -C upstream/cadaver rev-parse HEAD
git status --short
```

Expected: the history contains one new root plus 41 recreated commits. The
submodule points to the selected C commit. Upstream C implementation files are
only present inside the submodule. The contract test helper remains at root.

### Task 2: Build the C client from the submodule

**Files:**
- Modify: `tests/contract/build_profiles.py`
- Modify: `tests/contract/test_build_profiles.py`
- Create: `tests/contract/patches/readline-profile.patch`
- Delete: root `m4/readline.m4` after the C build works without it

**Interfaces:**
- Pinned C source: `ROOT / "upstream" / "cadaver"`.
- Build copy: `output_dir / "source"`, with `.git` entries excluded.
- Build outputs: one C binary for each of `readline` and `no-readline`.

- [ ] Add tests that source preparation copies the submodule, applies the
  readline patch, and runs `autogen.sh` when `configure` is missing. Keep an
  integration test for the two C binary paths.
- [ ] Run the focused test and verify it fails while the builder still uses the
  missing root `configure` file.
- [ ] Copy `upstream/cadaver` to `output_dir/source`, excluding `.git`, and
  apply `readline-profile.patch` to the copy.
- [ ] Run the copied source's `autogen.sh` if `configure` is absent.
- [ ] Configure and build both profiles from the copy in separate output
  directories. Keep the C binary name `cadaver`.
- [ ] Remove the root `m4/readline.m4` copy after the build succeeds.

**Verification:**

```sh
python3 -m unittest discover -s tests/contract -p 'test_build_profiles.py' -v
```

Expected: both C profiles build from a patched temporary copy of
`upstream/cadaver`, and their configuration files report the expected readline
setting. The submodule checkout remains clean.
- [ ] Commit as `build: build C contract profiles from submodule`.

### Task 3: Rename the Rust package and map C-specific identity

**Files:**
- Modify: `Cargo.toml`, `Cargo.lock`
- Modify: `src/main.rs`, `src/cli.rs`, `src/output.rs`, `src/app.rs`, and
  `src/lib.rs`
- Modify: `tests/cli.rs`, `tests/command.rs`, `tests/config.rs`,
  `tests/dav.rs`, `tests/rust_cli.rs`, `tests/session.rs`, and Rust CLI fixtures
- Create: `docs/cli-identity-map.md`

**Interfaces:**
- Cargo package and executable: `cadaver-rs`.
- Rust crate identifier: `cadaver_rs`.
- C executable and C fixtures retain their upstream identity.

- [ ] Add tests for the Rust executable name, help identity, error prefixes,
  version output, and absence of the Neon version line.
- [ ] Run the focused Rust CLI tests and verify the expected identity checks
  fail against the current `cadaver` output.
- [ ] Rename the Cargo package, update crate imports and
  `CARGO_BIN_EXE_cadaver-rs` references, and update user-facing Rust messages.
- [ ] Remove the C library version line from Rust output. Keep the existing
  project version unless a test or manifest requirement says otherwise.
- [ ] Keep `.cadaverrc`, `.cadaver-locks`, and the namespace unchanged.
- [ ] Write `docs/cli-identity-map.md` with the old C string, its source, its
  Rust replacement or compatibility treatment, and the tests that cover it.
- [ ] Update only Rust-specific expected output. Leave C fixtures unchanged.

**Verification:**

```sh
cargo test --locked --test rust_cli
cargo test --locked
cargo test --locked --no-default-features
```

Expected: the binary is named `cadaver-rs`; Rust help, errors, and version
output use the new identity and do not show Neon. Existing config and namespace
compatibility tests still pass.
- [ ] Commit as `feat: identify the Rust client as cadaver-rs`.

### Task 4: Run the shared contract suite against C and Rust

**Files:**
- Modify: `tests/contract/run.py`
- Modify: `tests/contract/test_contract.py`
- Modify: `tests/contract/test_harness.py`
- Modify: `tests/contract/build_profiles.py`
- Create: Rust-specific fixture overrides under `tests/contract/fixtures/rust/`
- Create: `tests/contract/run_matrix.py`

**Interfaces:**
- Runner options: required `--implementation c|rust`, `--binary PATH`, and the
  existing `--profile readline|no-readline`.
- Matrix targets: C and Rust, each with readline enabled and disabled.
- Fixture lookup: implementation-specific override first, then the existing
  profile and common fixtures.
- PTY input: feed one input line after the latest prompt appears for both
  implementations and profiles. For C readline, also wait until canonical and
  echo mode are disabled. Match changing remote paths, and retain case-specific
  initial `wait_for` markers.

- [x] Add runner tests for implementation selection, fixture override lookup,
  and fallback to the common fixture.
- [x] Run those tests and verify the new option and lookup behavior are missing.
- [x] Add implementation-aware fixture lookup and leave unreviewed output
  differences visible.
- [x] Add a runner test showing that a failed case does not prevent later cases
  from running.
- [x] Change contract execution to continue after a failed case and report all
  case results for the selected implementation.
- [x] Add `run_matrix.py` to build both implementations and run every case for
  both readline profiles. Summarize pass, fail, and timeout counts per target.
- [x] Confirm that C differences remain visible in the summary and that the
  runner does not rewrite shared fixtures while running the matrix.
- [x] Add a regression test showing that a PTY child which redraws its current
  prompt during input receives each script line after the line is accepted and
  a fresh prompt appears.
- [x] Apply the same prompt-paced input to C and Rust runs. Keep non-PTY input
  unchanged and send non-line input such as Ctrl-D as a single chunk.
- [x] In the C readline profile, wait for canonical and echo mode to be disabled
  after each prompt before sending input.
- [x] Add hard timeouts and process-group cleanup to PTY runs, C/Rust builds,
  and matrix contract runners.

**Verification:**

```sh
python3 -m unittest discover -s tests/contract -v
python3 tests/contract/run_matrix.py --output-dir /tmp/cadaver-rs-contract
```

Expected: the matrix attempts every case for all four targets, reports each
result, and keeps C and Rust fixture expectations separate.
- [x] Commit as `test: run contract suite against both clients`.

### Task 5: Write the project README

**Files:**
- Create: `README.md`
- Create: `docs/superpowers/specs/2026-11-21-cadaver-rs-migration.md`
- Create: `docs/superpowers/plans/2026-11-21-cadaver-rs-migration.md`
- Modify: `AGENTS.md` if its existing repository map still describes the C tree
  as the repository root

- [x] Write a short description of the Rust WebDAV client and its relationship
  to the C upstream submodule.
- [x] Document submodule initialization, Rust build and run commands, and the
  command to run both contract profiles against both clients.
- [x] Check that the Rust client is named `cadaver-rs` throughout and that the
  README does not describe it as using Neon.
**Verification:**

```sh
rg -n 'cadaver|neon' README.md
```

Expected: the README names the Rust executable `cadaver-rs`, links to the new
repository, and contains no Neon claim.
- [x] Commit as `docs: add cadaver-rs usage guide`.

### Task 6: Verify the new repository

**Files:**
- Verify the history, submodule, Rust package, contract scripts, and README.

- [x] Initialize nested submodules and confirm the C submodule remains clean.
- [x] Run Rust formatting, default and no-readline tests, Python contract tests,
  and the four-target contract matrix.
- [x] Check source and documentation whitespace. Preserve trailing spaces in
  captured terminal fixtures, and confirm the original checkout has no tracked
  changes from this migration.
- [x] Confirm the new repository's commits are local only. Do not push.

**Verification:**

```sh
git submodule update --init --recursive
cargo fmt --check
cargo test --locked
cargo test --locked --no-default-features
python3 -m unittest discover -s tests/contract -v
python3 tests/contract/run_matrix.py --output-dir /tmp/cadaver-rs-contract
git diff --check 1abfdec -- . ':(exclude)tests/contract/fixtures/**'
git status --short
```

Expected: all Rust and Python unit tests pass. The matrix reports all C and Rust
case outcomes without hiding known differences. The original checkout remains
unchanged and the new branch has not been pushed.
