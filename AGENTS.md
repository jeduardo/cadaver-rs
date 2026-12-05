# Repository guide

## Project

`cadaver-rs` is a Rust command-line WebDAV client. The original C client is a
pinned submodule at `upstream/cadaver`, used by contract comparison tests. The
Rust source lives at the repository root. Leave the C submodule unchanged.

## Source map

- `src/main.rs`: process entry point and argument forwarding.
- `src/app.rs`: application startup, command loop, and command handling.
- `src/cli.rs`: startup option parsing and error messages.
- `src/command.rs`: interactive command parsing and aliases.
- `src/config.rs`: runtime options and `.cadaverrc` loading.
- `src/session.rs`: HTTP and WebDAV requests, connection setup, TLS, and
  authentication.
- `src/dav/`: WebDAV paths, resources, transfers, locks, properties, search,
  and version operations.
- `src/local.rs`: local file operations and edit temporary files.
- `src/output.rs`: help text and terminal output formatting.
- `src/terminal.rs`: command input, line editing, and credential prompts.
- `tests/`: Rust unit and integration tests.
- `tests/contract/`: shared fixtures, the C and Rust runners, and the matrix
  command.
- `docs/cli-identity-map.md`: Rust identity choices and compatibility names.
- `upstream/cadaver/`: pinned C source used by the contract matrix.

## How the pieces fit

`main` passes command-line arguments to `app::run`. The application parses
startup options, loads configuration, opens a WebDAV session, and runs the
interactive command loop. `command.rs` parses command lines. `session.rs` sends
requests through the HTTP client, while `dav/` contains WebDAV operations.
Terminal input and output use `terminal.rs` and `output.rs`.

Keep `.cadaverrc`, `.cadaver-locks`, and the WebDAV custom-property namespace
unchanged. Update `docs/cli-identity-map.md` when changing user-visible
identity strings or compatibility names.

## Build and checks

Build the Rust client and run tests with and without readline:

```sh
make
make build-release
cargo build --locked
make test
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
```

`make test` runs unit and integration tests for both feature profiles. The
Python helper tests in `tests/contract/test_*.py` are available for local use
and are not run in CI. Changes to the Python contract harness do not need new
unit tests. `make test-contract` exercises the harness against the Rust client
and builds and tests both Rust profiles without the C submodule. Set
`COVERAGE=1` on either Rust target to collect source coverage.
`make test-full` runs both Rust targets with coverage and merges data separately
for each profile. Coverage needs `cargo-llvm-cov` and the matching Rust
`llvm-tools` component. Outputs default to
`/tmp/cadaver-rs-contract/coverage`. `COVERAGE_DIR` changes that path.

To run the C profiles or all four contract profiles, initialize the C
submodule and use these Make targets:

```sh
git submodule update --init --recursive
make test-contract-c
make test-contract-matrix
```

The C profile builder uses a temporary source copy and does not change the
submodule. The matrix runner only tests supplied binaries. It reports output
differences instead of hiding them in shared fixtures. A nonzero exit means a
build or contract check failed. Set `CONTRACT_OUTPUT_DIR` to change the default
`/tmp/cadaver-rs-contract` output path.

## Release and pull request titles

Release Please uses the squash merge commit subject to decide whether to
publish. Use `feat`, `feature`, `fix`, `perf`, or `revert` for user-facing Rust
source changes. Use `chore(ci):` for workflow, coverage, release automation, or
agent-rule changes. Use `build(deps):` for dependency updates, including GitHub
Actions. Use `docs:` for documentation-only changes, and `test:` for tests-only
changes. Add `!` only for a user-facing breaking change.

The required PR checks reject a release-triggering title when no `src/` file
changes. CI-only configuration changes without a `src/` change must use
`chore(ci):`, except dependency updates, which use `build(deps):`. The squash
title should match the PR title.
