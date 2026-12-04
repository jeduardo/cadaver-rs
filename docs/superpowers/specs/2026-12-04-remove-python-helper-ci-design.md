# Python helper tests in CI

## Intent

Remove the standalone Python helper unit-test suites from CI while keeping the
Rust contract matrix, which exercises the Python harness against the client.

## Goals

- Remove the `Run Python helper tests` step from `.github/workflows/ci.yml`.
- Keep Rust tests, Rust contract tests, and coverage jobs in CI.
- Keep existing Python helper test files for local use.
- State in `AGENTS.md` that harness changes do not require new unit tests and
  that `make test-contract` checks the harness with the Rust client.
- Update the Phase 7 CI notes to match the workflow.

## Non-goals

- Delete Python helper test files.
- Remove Python from the contract runner or change contract coverage.
- Change C source, the upstream submodule, or release behavior.

## Approaches

1. Remove only the standalone helper test step, retain the local tests, and
   keep the contract matrix in CI. This meets the request without dropping
   integrated harness coverage.
2. Delete the helper tests as well. This goes beyond removing them from CI and
   would remove a local check, so it is not recommended.
3. Keep a selected subset of helper suites in CI. This still runs Python helper
   tests in CI, so it does not meet the request.

Use approach 1. The existing helper tests remain available for local runs.

## Constraints and checks

- Keep Linux and macOS as the supported CI platforms.
- Validate the workflow with `actionlint` and the existing release-config
  helper test.
- Run `make test` and `make test-contract` locally. Required CI checks must pass
  before merging.
- Do not move the v0.2.0 tag until this change is merged and checked.
