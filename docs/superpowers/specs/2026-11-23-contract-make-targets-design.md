# Contract test Make targets

## Intent

Make the normal contract test command build and test Rust without requiring a
C build. Keep separate commands for C-only checks and the full C/Rust
comparison.
The Python contract runner must only test supplied binaries. The Makefile owns
all client builds.

## Goals

- `make contract` builds and tests Rust with and without readline.
- `make contract-c` builds and tests C with and without readline.
- `make contract-matrix` builds and tests both implementations in both profiles.
- Keep the Python matrix runner defaulting to both clients when all four
  binaries are supplied.
- Keep contract output under a configurable directory, defaulting to
  `/tmp/cadaver-rs-contract`.

## Non-goals

- Change contract cases, fixtures, or expected output.
- Change how either client is built.
- Make the matrix pass by hiding known differences.

## Approaches

The Makefile could call the per-binary contract runner directly, or a
build-free matrix runner could accept the binaries and keep shared timeout,
logging, and summary behavior. Use the matrix runner for test execution and the
Makefile for all builds. This keeps the build steps visible and the runner
focused on testing.

## Design

The Python matrix runner accepts an implementation selection for `c`, `rust`,
or `both`, plus paths to the prebuilt profile binaries. Omitted selection keeps
`both` as the default and requires all four paths. The runner executes tests and
writes logs and summaries. It does not build binaries.

The Makefile exposes `contract`, `contract-c`, and `contract-matrix` targets,
all using a shared `CONTRACT_OUTPUT_DIR` variable. The Rust target builds both
profiles with Cargo. The C target calls the existing C profile builder. The
full matrix builds both clients before invoking the runner. The README and
repository guide document the targets and their requirements.

The Rust-only target does not require the C submodule or C build tools. The
C-only and full matrix targets require the initialized C submodule and its
existing Autotools, compiler, OpenSSL, and `pkg-config` requirements.

## Acceptance checks

- The Python unit tests prove the runner only executes supplied binaries and
  selects the requested implementations, while the default still selects both.
- The matrix summary reports the exit status for each implementation profile.
- `make -n contract`, `make -n contract-c`, and `make -n contract-matrix` show
  the expected build steps before the runner arguments.
- The contract helper tests pass.
- The README keeps the user's existing edits and wraps lines at 80 columns.
