# Remove Python Helper Tests from CI Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use
> superpowers:executing-plans to implement this plan task-by-task. Steps use
> checkbox (`- [ ]`) syntax for tracking.

**Goal:** Stop running standalone Python helper unit suites in CI while
keeping the Rust contract matrix and local helper tests.

**Architecture:** Remove only the Python helper test step from the CI test
job. Keep `make test-contract` in CI because it exercises the contract harness
with the Rust client. Update repository guidance and the Phase 7 notes to
match.

**Tech Stack:** GitHub Actions, Rust, Python unittest, `actionlint`.

**Spec:** `docs/superpowers/specs/2026-12-04-remove-python-helper-ci-design.md`

## Global Constraints

- Keep CI on Linux and macOS.
- Keep `make test-contract` and the coverage jobs in CI.
- Keep existing Python helper test files for local use.
- Python contract harness changes do not require new unit tests.
- Do not modify C source or `upstream/cadaver`.
- Do not move the v0.2.0 tag before this change is merged and checked.
- Do not push this follow-up branch without fresh explicit approval.

## Review Focus

- The workflow no longer runs the standalone Python helper suite loop.
  Check `.github/workflows/ci.yml` directly.
- The Rust contract step remains in the Linux and macOS test jobs. Run
  `make test-contract` locally and confirm the workflow step remains.
- The CI YAML remains valid. Run `actionlint .github/workflows/ci.yml`.

---

### Task 1: Remove the helper test step and update guidance

**Files:**
- Modify: `.github/workflows/ci.yml`
- Modify: `AGENTS.md`
- Modify: `docs/superpowers/specs/2026-12-02-phase-7-ci-release-design.md`
- Modify: `docs/superpowers/plans/2026-12-02-phase-7-ci-release.md`
- Create: `docs/superpowers/specs/2026-12-04-remove-python-helper-ci-design.md`

**Interfaces:**
- Consumes: `make test-contract` as the Rust contract test entry point.
- Produces: CI without standalone Python helper suite runs, with repository
  guidance explaining the local tests and integration check.

- [x] Remove the `Run Python helper tests` step and its suite loop from
  `.github/workflows/ci.yml`. Keep Python setup and the Rust contract step.
- [x] Update `AGENTS.md` to say existing helper tests are available locally,
  new Python contract harness unit tests are not required, and
  `make test-contract` checks the harness against the Rust client.
- [x] Update the Phase 7 spec's CI goals and design to describe the current
  workflow. Add a follow-up note to the Phase 7 plan without changing its
  historical implementation checkboxes.
- [x] Run `actionlint .github/workflows/ci.yml`.
- [x] Confirm the helper test loop is absent and the `make test-contract` step
  remains in the workflow.
- [x] Run `make test`.
- [x] Run `make test-contract` using the CI-equivalent contract path. On macOS,
  temporarily point `/tmp/cadaver-rs-contract/contract` at this checkout and
  restore its previous target after the run. Set `RUST_TARGET_DIR` to an
  absolute path.
- [x] Run the existing release configuration helper test locally:

  ```sh
  PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover \
    -s tests/contract -p test_release_config.py -v
  ```
- [x] Commit the verified changes with a `chore(ci):` commit subject. Do not
  push without fresh explicit approval.
