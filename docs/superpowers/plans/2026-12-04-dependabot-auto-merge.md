# Dependabot auto-merge Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use
> superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use
> checkbox (`- [ ]`) syntax for tracking.

**Goal:** Queue Dependabot patch and minor updates for native GitHub auto-merge
once all Linux and macOS CI checks pass.

**Architecture:** A `pull_request_target` workflow filters Dependabot updates,
uses a GitHub App installation token to enable squash auto-merge, and does not
check out pull request code. Repository settings enable auto-merge and require
all four test and coverage checks on `main`.

**Tech Stack:** GitHub Actions, GitHub App installation tokens, GitHub branch
protection, Python `unittest`, and `actionlint`.

**Spec:** `docs/superpowers/specs/2026-12-04-dependabot-auto-merge-design.md`

## Global Constraints

- Automatically queue only Dependabot patch and minor updates.
- Require `Test (ubuntu-latest)`, `Test (macos-latest)`,
  `Coverage (ubuntu-latest)`, and `Coverage (macos-latest)` on `main`.
- Use the GitHub App token only to enable native auto-merge.
- Do not check out or execute pull request code in the auto-merge workflow.
- Do not reuse a personal access token or a token from another repository.
- Keep the existing worktree and `tests/contract/__pycache__/` intact.
- Do not change the Python helper test steps in CI in this task.

## Deferred Follow-up

Review whether the Python helper suites should remain in CI. This is tracked
separately and stays out of this implementation.

## Review Focus

- Non-Dependabot pull requests must not get auto-merge enabled. Pin the author
  check in the workflow configuration test.
- Major updates must remain manual. Pin the patch and minor update filters in
  the workflow configuration test.
- Pull request code must not run in the privileged workflow. Assert that the
  workflow has no checkout step, and run `actionlint`.
- Pending or failed CI checks must block merging. Verify that all four CI
  contexts are required by `main` branch protection.
- A change to the PR head must not rely on stale checks. Require the branch to
  be up to date before GitHub merges it.

---

### Task 1: Add the Dependabot auto-merge workflow

**Files:**
- Modify: `tests/contract/test_release_config.py`
- Create: `.github/workflows/dependabot-auto-merge.yml`

**Interfaces:**
- Consumes: the existing CI check names in `.github/workflows/ci.yml`.
- Produces: a workflow that requests native squash auto-merge for patch and
  minor Dependabot updates using an installation token from
  `actions/create-github-app-token@v2`.

- [ ] **Step 1: Add the failing workflow configuration test**

Add `DependabotAutoMergeConfigTests.test_dependabot_auto_merge_uses_app_token`
to `tests/contract/test_release_config.py`. Assert that the workflow listens
for opened, reopened, and `synchronize` `pull_request_target` events; checks for
`dependabot[bot]`; filters for the patch and minor metadata values; requests an
installation token using `DEPENDABOT_APP_ID` and
`DEPENDABOT_APP_PRIVATE_KEY`; passes that token to
`gh pr merge --auto --squash`; and contains no checkout action.

- [ ] **Step 2: Run the test and confirm the expected failure**

Run:

```sh
python3 -m unittest discover \
  -s tests/contract -p test_release_config.py -v
```

Expected: the new test fails because the workflow file does not exist.

- [ ] **Step 3: Create `.github/workflows/dependabot-auto-merge.yml`**

Use `dependabot/fetch-metadata@v3` and
`actions/create-github-app-token@v2`. Grant the workflow read access to
contents and pull requests. Request `contents: write` and
`pull-requests: write` for the App token. Use the installation token for the
`gh pr merge --auto --squash` command only. Do not add a checkout step.

- [ ] **Step 4: Run the focused test and lint the workflow**

Run:

```sh
python3 -m unittest discover \
  -s tests/contract -p test_release_config.py -v
actionlint .github/workflows/dependabot-auto-merge.yml
```

Expected: both commands exit successfully.

### Task 2: Enable auto-merge and require CI on `main`

**Files:**
- No repository files. Change GitHub repository settings through `gh api`.

**Interfaces:**
- Consumes: the four check names listed in the global constraints.
- Produces: repository auto-merge enabled and `main` protected by those
  required checks, with strict up-to-date checks and no new review requirement.

- [ ] **Step 1: Configure required status checks on `main`**

Use the GitHub branch protection API to require the four exact check names
listed above, with `strict: true`. Do not add a review requirement or unrelated
branch rules.

- [ ] **Step 2: Enable repository auto-merge**

Set the repository `allow_auto_merge` setting to `true` after branch protection
is in place.

- [ ] **Step 3: Verify repository settings**

Read the `main` protection and repository settings back with `gh api`. Confirm
that the four required contexts are present, strict checks are enabled, no
review requirement was added, and auto-merge is enabled.

### Task 3: Run the workflow regression suite

**Files:**
- No additional files.

- [ ] **Step 1: Run all Python helper suites used by CI**

Run each of `test_contract.py`, `test_coverage.py`, `test_harness.py`,
`test_release_config.py`, `test_run_matrix.py`, `test_webdav_server.py`, and
`test_ci_caching.py` with:

```sh
python3 -m unittest discover -s tests/contract -p '<SUITE>' -v
```

Expected: all suites pass.

- [ ] **Step 2: Inspect the final diff and repository settings**

Run `git diff --check`, review the workflow and test diff, and repeat the
GitHub API settings checks from Task 2. Record that
`DEPENDABOT_APP_ID` and `DEPENDABOT_APP_PRIVATE_KEY` must be configured before
the workflow can enable auto-merge.
