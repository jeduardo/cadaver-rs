# Task7 Contract Integration Plan

> **For agentic workers:** Use `superpowers:executing-plans` to implement this
> plan task by task. Steps use checkbox syntax for tracking.

**Goal:** Bring the compatible C contract suite from the task7 worktree into
`rust-port`, then remove that worktree without losing protected files.

**Architecture:** Transfer contract files only. Preserve Rust source, C source,
and the pinned `upstream/cadaver` submodule. Reconcile fixtures against the C
source already on `rust-port`; do not import task7's C source edits.

**Tech Stack:** Python unittest contract harness, C configure/make builds.

**Spec:** `2026-11-15-rust-port-contract-modules.md` (referenced from the
removed task7 worktree; the source file was unavailable when this plan was
copied).

## Global Constraints

- Do not modify C source or `upstream/cadaver`.
- Preserve Python cache directories and `configure~`.
- Keep C builds in temporary directories.
- Do not push or integrate unrelated branches.
- Preserve Rust source and existing Rust tests.

## Review Focus

- C auth fixtures must match current overlong-credential behavior.
- Fixture comparisons must remain byte-exact outside listed normalizations.
- Contract execution must not collide with the existing listener on port 18080.
- Worktree cleanup must retain untracked files not transferred to the target.
- Existing Rust files and the submodule pin must be unchanged.

---

### Task 1: Review and transfer contract files

**Files:** `tests/contract/**` in the target repository; C source files are
excluded.

- [x] Compare task7 contract files and pending edits with `rust-port`.
- [x] Transfer only contract harness, cases, server, docs, helpers, and
  fixtures.
- [x] Adjust or omit fixtures that require task7 C source changes.
- [x] Confirm C source, Rust source, and submodule revisions are unchanged.

### Task 2: Validate the transferred suite

**Files:** No additional source files.

- [x] Run the Python harness tests and both C profiles in a temporary copy
  using port 18082 because the existing listener owns port 18080.
- [x] Build C profiles in the temporary verification copy using OpenSSL 3.
- [x] Leave the existing listener on port 18080 untouched.

### Task 3: Preserve files and remove the worktree

**Files:** Task7 worktree and its Git worktree registration.

- [x] Preserve `configure~`, cache directories, and unrelated worktree files
  in `/tmp/cadaver-task7-worktree-preserved-2026-11-26.tar.gz`.
- [x] Remove the task7 worktree after validating transferred files and retained
  artifacts.
- [x] Remove the other obsolete task worktrees and local task branches.
- [x] Confirm `rust-port` status, source protection, and remaining worktrees.
