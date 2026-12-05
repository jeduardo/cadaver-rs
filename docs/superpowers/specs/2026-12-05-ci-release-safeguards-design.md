# CI coverage and release safeguards

## Intent

Make coverage and release rules apply to pull requests, regardless of whether a
person or an agent opens them. CI-only changes must not create a product
release.

## Goals

- Require at least 80% Codecov patch coverage before merging.
- Require project coverage not to decrease from the base commit.
- Require both Codecov status checks in `main` branch protection, alongside the
  existing test and coverage checks.
- Keep draft releases, while making Release Please create tags immediately so
  it can find the latest version on later runs.
- Require CI-only pull requests to use a non-release title and document the
  commit rules in `AGENTS.md`. Use `build(deps)` for dependency updates.
- Keep this work classified as `chore(ci)` so Release Please does not create a
  product release for it.

## Non-goals

- Raise the project-wide coverage floor.
- Require 100% line coverage or use line coverage as a substitute for testing
  important branches and failures.
- Change Rust product behavior, the C client, or `upstream/cadaver`.
- Merge the open 0.3.0 release PR.

## Approaches

1. Require Codecov's patch status in branch protection and set the target in
   `.codecov.yml`. This checks the same changed-line metric Codecov reported
   and avoids maintaining a second coverage parser. This is the selected
   approach.
2. Parse `cargo-llvm-cov` output in a custom CI script. This avoids relying on
   Codecov status delivery, but duplicates coverage logic and report handling.
3. Add agent instructions only. This helps contributors classify changes, but
   cannot block a human or automated merge.

## Design

Set Codecov patch coverage to 80% with no allowed shortfall. Set project
coverage to `auto` with no allowed decrease. Make the Codecov patch and project
statuses required branch checks. Keep the existing coverage upload step.

Set `force-tag-creation` in the Release Please config while retaining draft
releases. Add a pull request title check that rejects release-triggering titles
for changes that do not touch Rust source, and requires `chore(ci)` for
CI-only configuration changes. Allow `build(deps)` for dependency PRs that
update CI files, including Dependabot GitHub Actions updates. The check runs
inside the existing required Test jobs. Add local tests for the title rules
and configuration, and document conventional commit rules in `AGENTS.md`.

The current 0.3.0 Release Please PR is based on old history. Do not merge it.
After the safeguards are verified, close it as obsolete if Release Please has
not already corrected it.

## Constraints

- Work in an isolated worktree based on `origin/main`.
- Make no changes to Rust or C product behavior.
- Keep the `main` branch's existing four required test and coverage checks.
- Use a `chore(ci):` PR title and commit subject.
- Do not merge this pull request until its required checks pass.
