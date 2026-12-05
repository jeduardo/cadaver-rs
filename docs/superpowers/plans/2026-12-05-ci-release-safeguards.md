# CI coverage and release safeguards Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use
> superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use
> checkbox (`- [ ]`) syntax for tracking.

**Goal:** Gate merges on coverage, prevent stale Release Please history, and
keep CI-only changes out of product releases.

**Architecture:** Codecov reports an 80% patch status and a no-drop project
status. GitHub branch protection requires those statuses. Release Please keeps
draft releases but creates tags immediately. A PR title check rejects
release-worthy titles for changes without Rust source and requires `chore(ci)`
for CI-only configuration changes. Dependency PRs may use `build(deps)`.

**Tech Stack:** GitHub Actions, Codecov YAML, Python, Release Please.

**Spec:** `docs/superpowers/specs/2026-12-05-ci-release-safeguards-design.md`

## Global Constraints

- Work on a branch based on `origin/main` in an isolated worktree.
- Patch coverage target is 80% with no allowed shortfall.
- Project coverage must not drop from the base commit.
- Keep all four existing test and coverage contexts required.
- Require `codecov/patch` and `codecov/project` in branch protection after
  confirming Codecov posts those contexts.
- CI-only changes use `chore(ci):`, except dependency updates use
  `build(deps):`. Neither changes Rust product behavior.
- Do not edit C files or `upstream/cadaver`.
- Do not push without an explicit request. Do not merge this work.

## Review Focus

- Codecov fails to post a status when reports are missing. Configure missing
  status handling and verify Codecov reports both expected contexts.
- Release Please scans old commits while a draft release has no tag. Verify
  `force-tag-creation` is present and the existing 0.3.0 PR is not merged.
- CI-only changes are mislabeled with a release-triggering PR title. Verify the
  title check sees the changed paths and rejects that title. Confirm
  `build(deps)` GitHub Actions updates remain allowed.
- The title check rejects product changes that do touch Rust source. Verify a
  `fix(session)` title with a `src/` path passes.
- Existing branch protection requirements are lost while adding Codecov
  contexts. Read back and verify all six contexts are required.

---

### Task 1: Add coverage, release, and PR-title safeguards

**Files:**
- Create: `.codecov.yml`
- Create: `scripts/check_pr_release_type.py`
- Create: `tests/contract/test_pr_title_policy.py`
- Modify: `.github/workflows/ci.yml`
- Modify: `.release-please-config.json`
- Modify: `tests/contract/test_release_config.py`
- Modify: `AGENTS.md`
- Create: `docs/superpowers/specs/2026-12-05-ci-release-safeguards-design.md`
- Create: `docs/superpowers/plans/2026-12-05-ci-release-safeguards.md`

**Interfaces:**
- The PR-title script reads the title from its first argument and changed file
  names from standard input. It exits nonzero when a release-triggering title
  is used without a `src/` change, or CI-only changes use a release title. It
  requires `chore(ci):` except for `build(deps):` dependency updates.
- The existing `Test (${{ matrix.os }})` job runs the script for pull requests
  using the PR files API and its existing required check context.

- [x] **Step 1: Write failing configuration and title tests.** Extend
  `tests/contract/test_release_config.py` to assert the Codecov targets and
  Release Please tag setting. Add `tests/contract/test_pr_title_policy.py`
  cases for CI-only titles, release PR titles, Cargo and GitHub Actions
  dependency updates, and product changes.
- [x] **Step 2: Run the new tests and confirm the expected failures.** Run
  `python3 tests/contract/test_release_config.py` and
  `python3 tests/contract/test_pr_title_policy.py`. They must fail because the
  new settings and script are missing.
- [x] **Step 3: Add the minimum implementation.** Set Codecov patch coverage to
  `80%` with `threshold: 0%`, project coverage to `auto` with `threshold: 0%`,
  and missing report handling to failure. Add `force-tag-creation: true`.
  Implement the title validator and run it from the required Test job for PRs.
  Allow `build(deps):` for dependency updates to CI files. Add
  `pull-requests: read` permission for the PR files API. Add the commit
  classification rules to `AGENTS.md`.
- [x] **Step 4: Run the tests and confirm they pass.** Run
  `python3 tests/contract/test_release_config.py` and
  `python3 tests/contract/test_pr_title_policy.py`.
- [x] **Step 5: Verify the workflow and local changes.** Run
  `make test`, `cargo fmt --all -- --check`, and `git diff --check`. Manually
  check the PR-title command with a CI-only `fix` title, `chore(ci)`, a
  Release Please `chore(main)` title, a dependency `build(deps)` title, and a
  source `fix(session)` title.

### Task 2: Verify Codecov contexts and preserve branch protection

**Files:**
- External setting: `main` branch required status checks.

**Interfaces:**
- Requires the Codecov YAML and workflow changes from Task 1.
- Adds the exact Codecov status contexts reported on the test pull request.

- [ ] **Step 1: After explicit permission to push, publish the branch and open
  a pull request titled `chore(ci): enforce coverage and release rules`.** Do
  not merge it.
- [ ] **Step 2: Wait for the pull request checks and confirm Codecov reports
  `codecov/patch` and `codecov/project`.** Confirm the patch target is 80% and
  the project status passes without a coverage drop.
- [ ] **Step 3: Verify Dependabot can upload coverage.** Inspect the latest
  GitHub Actions Dependabot run. If the Codecov upload needs a Dependabot
  secret, stop before changing branch protection and ask the owner to add
  `CODECOV_TOKEN` as a Dependabot secret.
- [ ] **Step 4: Append the Codecov contexts to `main` branch protection only
  after Dependabot uploads succeed.** Preserve the four existing Test and
  Coverage contexts. Read the protection settings back and confirm all six
  are required.
- [ ] **Step 5: Recheck the pull request status and confirm all six required
  checks pass.** Do not merge.
- [ ] **Step 6: Confirm the open 0.3.0 Release Please PR remains unmerged.**
  After the release fix reaches `main`, verify Release Please no longer
  proposes already-released changes, then close the stale PR if needed.
- [ ] **Step 7: Confirm the CI PR title and commit classification are
  non-releasing.** Do not publish a release or change the package version.
