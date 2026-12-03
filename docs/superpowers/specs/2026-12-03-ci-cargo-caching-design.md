# CI Cargo Caching Design

## Intent

Reduce repeated Cargo downloads and dependency builds in the Linux and macOS CI
jobs without keeping per-run contract or coverage data in the cache.

## Goals

- Use `Swatinem/rust-cache` in both test and coverage jobs.
- Put Cargo target directories under the workspace `target/` directory so the
  cache action can find compiled dependencies.
- Keep contract logs, temporary workspaces, coverage reports, and raw LLVM
  profiles under `runner.temp`.
- Keep readline, no-readline, and coverage build directories separate.

## Non-goals

- Cache `.profraw` files or coverage reports.
- Cache Python packages. The helper tests install no Python packages.
- Change what CI tests or reports.

## Approaches

1. Keep all build output under `runner.temp` and cache only Cargo downloads.
   This is the smallest change, but does not cache compiled dependencies.
2. Put Cargo targets under workspace `target/`, keep run data under
   `runner.temp`, and use `rust-cache`. This is the selected approach because
   it can reuse dependency builds without retaining per-run coverage data.

## Design

Add a Makefile variable for the Rust target root. Derive the normal, test, and
coverage target directories from it. CI sets the root to
`${{ github.workspace }}/target/ci`; local builds use an ignored `target/ci`
directory by default. Keep `CONTRACT_OUTPUT_DIR` and `COVERAGE_DIR` as the
locations for logs, temporary workspaces, raw profiles, and reports.

Place `Swatinem/rust-cache@v2` after toolchain setup in each test and coverage
job. Its normal Cargo registry and binary caches remain enabled. The test and
coverage jobs keep distinct default cache keys. The coverage job installs
`cargo-llvm-cov` after the cache step so the installed binary can be saved for
later runs.

The fixed contract path aliases remain unchanged.
