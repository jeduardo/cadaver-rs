# Dependabot auto-merge design

## Intent

Automatically merge safe Dependabot updates after all required Linux and macOS
CI checks pass, while keeping major updates for review.

## Current state

- `.github/workflows/ci.yml` runs test and coverage jobs on Linux and macOS for
  pull requests and pushes to `main`.
- The required check names are `Test (ubuntu-latest)`,
  `Test (macos-latest)`, `Coverage (ubuntu-latest)`, and
  `Coverage (macos-latest)`.
- GitHub auto-merge is disabled, and `main` has no branch protection or
  rulesets.
- The main CI workflow runs release-please only on pushes to `main`.
- The repository currently has `CODECOV_TOKEN`, but no GitHub App credentials.

## Design

Add `.github/workflows/dependabot-auto-merge.yml`. It runs for Dependabot pull
requests when opened, reopened, or updated. It uses `dependabot/fetch-metadata`
to identify update types, and enables squash auto-merge only for patch and
minor updates. Major updates remain manual.

The workflow uses `actions/create-github-app-token` to create a short-lived
installation token. It uses that token only to enable native GitHub
auto-merge. The workflow does not check out or run pull request code. The App
needs `contents: write` and `pull-requests: write` access to this repository.
The repository needs `DEPENDABOT_APP_ID` and `DEPENDABOT_APP_PRIVATE_KEY`
secrets. Using the App token lets the merge trigger the existing push
workflows, including main CI and release-please.

Enable GitHub auto-merge for the repository. Protect `main` by requiring all
four named CI checks to pass and requiring the branch to be up to date. Do not
require pull request reviews. GitHub's native auto-merge will wait for the
required checks before merging.

## Verification

Add a regression check to `tests/contract/test_release_config.py` for the
workflow trigger, permissions, Dependabot author filter, patch/minor filter,
App-token action, merge command, and absence of checkout. Run that Python test
and `actionlint`. Verify the repository setting and branch protection through
the GitHub API.

## Deferred follow-up

Review whether the Python helper suites should remain in CI. Do not change
those CI steps as part of this work.

## Non-goals

- Automatically merge major version updates.
- Change release-please behavior or CI job definitions.
- Check out, build, or execute pull request code in the auto-merge workflow.
- Add a personal access token or reuse the release token from another
  repository.
