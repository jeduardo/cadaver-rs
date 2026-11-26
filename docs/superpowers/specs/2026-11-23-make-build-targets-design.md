# Make build targets design

## Intent

Make the Rust application easy to build through the repository Makefile. A bare
`make` should build the default Rust profile. Tests remain explicit targets.

## Approved approach

Set `build` as the Makefile default goal. `make` and `make build` run
`cargo build --locked`, which uses Cargo's default features and builds the
readline-enabled application. Add `make build-release` to run
`cargo build --release --locked` with the same features.

The Cargo builds use their normal `target/` output paths. Existing contract
build targets continue to use their isolated output directories. Keep all test
target names and behavior unchanged.

## Other approach considered

Adding explicit build targets while leaving `test` as the default would avoid
changing bare `make`, but would keep the default action surprising for an
application Makefile. The user chose the default build target.

## Documentation and checks

Update README build instructions to show `make` and `make build-release`.
Keep direct Cargo commands available in the documentation. Verify target
commands with Make dry runs, then run both build targets. Do not add tests of
the contract matrix or its Make wiring.
