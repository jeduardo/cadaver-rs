# Make test and coverage targets

## Intent

Use familiar Make targets for Rust tests and contract checks. Let either Rust
check collect coverage on request, and provide one target that combines unit
and contract coverage.

## Goals

- `make test` runs Rust unit and integration tests with and without readline.
- `make test-contract` builds and tests Rust readline and no-readline profiles.
- `make test-contract-c` and `make test-contract-matrix` retain the C-only and
  four-profile checks under consistent names.
- `COVERAGE=1` enables Rust source coverage for `test` and `test-contract`.
- `make test-full` runs both Rust test targets with coverage, merges their
  coverage data, and reports each readline profile separately.
- Coverage output stays outside the checkout and has a configurable directory.

## Non-goals

- Measure Python harness or C client source coverage.
- Combine readline and no-readline coverage into one report.
- Hide contract differences or update fixtures.
- Change contract cases or client behavior.

## Design

`test` runs Cargo unit and integration tests for default features and
`--no-default-features`. The Python helper suite remains a separate command
because it includes a C profile build test.

`test-contract` replaces `contract`. The C-only and four-profile targets are
renamed to `test-contract-c` and `test-contract-matrix`. Builds remain in Make,
and `run_matrix.py` continues to run only supplied binaries.

`COVERAGE=1` enables LLVM source coverage on `test` and `test-contract`. The
coverage toolchain is `cargo-llvm-cov` with the matching Rust `llvm-tools`
component. `COVERAGE_DIR` defaults to
`$(CONTRACT_OUTPUT_DIR)/coverage`. Coverage data, reports, and instrumented
binaries are stored there. In contract coverage mode, Make runs the existing
per-profile runner once for each binary and sets a separate
`LLVM_PROFILE_FILE` for each run. The matrix runner stays unchanged.

`test-full` always enables coverage. It runs `test`, then `test-contract`, then
merges available raw profile data for each feature profile. It still attempts
the second test target and the merge when an earlier test command fails. It
returns nonzero if either test target or the merge fails. It does not combine
readline and no-readline data.

Coverage reports include project Rust source only. Each profile has a text
summary, an HTML report, and a merged `.profdata` file. Raw `.profraw` files
remain available for further analysis. Contract case failures remain visible
in the test result and do not prevent coverage generation.

## Acceptance checks

- Make dry runs show `test`, `test-contract`, `test-contract-c`,
  `test-contract-matrix`, and `test-full` using the expected profile paths.
- `COVERAGE=1` changes the Rust test and contract commands to use coverage
  instrumentation. The default targets do not require coverage tools.
- Coverage aggregation merges unit and contract profiles per feature profile,
  creates reports, and rejects missing or invalid profile data.
- `test-full` attempts both suites and aggregation after a test failure, then
  exits nonzero.
- Contract helper tests pass. Known behavior differences remain visible.
- README and `AGENTS.md` document target names, coverage prerequisites, and
  output directories without losing existing edits.
