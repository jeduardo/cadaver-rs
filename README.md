# cadaver-rs

[![CI][ci-badge]][ci-workflow] [![Codecov][codecov-badge]][codecov-report]

[ci-badge]:
  https://github.com/jeduardo/cadaver-rs/actions/workflows/ci.yml/badge.svg
[ci-workflow]:
  https://github.com/jeduardo/cadaver-rs/actions/workflows/ci.yml
[codecov-badge]:
  https://codecov.io/gh/jeduardo/cadaver-rs/branch/main/graph/badge.svg
[codecov-report]: https://codecov.io/gh/jeduardo/cadaver-rs

`cadaver-rs` is a Rust command-line client for WebDAV. It is a port of
Cadaver 0.28.0. This repository keeps its source separate from the
[original C project](https://github.com/notroj/cadaver). The pinned C source in
`upstream/cadaver` is used by the contract test matrix to compare both clients.

The port is contract-led and source-informed. Contract tests define the
behavior the Rust client must match. The original C source helps clarify
behavior the tests do not fully describe, including edge cases and message
wording.

## Clone and build

Clone with the C submodule initialized:

```sh
git clone --recurse-submodules https://github.com/jeduardo/cadaver-rs.git
cd cadaver-rs
make
```

`make build` also builds the debug executable. Use `make build-release` for an
optimized build. The equivalent Cargo commands are `cargo build --locked` and
`cargo build --release --locked`.

For an existing checkout, initialize the submodule with:

```sh
git submodule update --init --recursive
```

The Rust client can be built and contract-tested without the C submodule. It
is required for the C contract target and the full matrix.

## Run

Connect to a WebDAV server:

```sh
cargo run --release --locked -- https://webdav.example.test/
```

Replace the example URL with your server URL. To run the built executable
directly, use `target/release/cadaver-rs`.

Release binaries use rustls and do not require OpenSSL. Linux x86_64 release
archives are built on Ubuntu 22.04 and need glibc 2.35 or later.

### Traditional encrypted PEM keys

Traditional encrypted PEM keys using AES-CBC and DES-family CBC ciphers are
supported. Convert keys encrypted with other ciphers to encrypted PKCS#8 with:

```sh
openssl pkcs8 -topk8 -in client-key.pem -out client-key-pkcs8.pem \
  -v2 aes-256-cbc
```

The command prompts for the existing key password and a new password.

The default build enables readline support. Build without it by passing
`--no-default-features` to Cargo.

## Tests

Run the Rust unit and integration tests with and without readline support:

```sh
make test
```

The equivalent Cargo commands are `cargo test --locked` and
`cargo test --locked --no-default-features`.

Run the Python contract helper suite. It includes a C profile build check:

```sh
python3 -m unittest discover -s tests/contract -v
```

Run the contract cases against the Rust client:

```sh
make test-contract
```

This builds and tests both Rust readline profiles. It does not build C or
require the C submodule. To run the cases against C, use
`make test-contract-c`. For all four implementation and readline profiles,
use `make test-contract-matrix`. All contract targets need Python 3. The Rust
target also needs Rust and Cargo. The C targets need the initialized submodule,
a C compiler, Autotools, Make, `pkg-config`, and OpenSSL development files.

### Coverage

Install `cargo-llvm-cov` and the matching Rust LLVM tools component:

```sh
cargo install cargo-llvm-cov
rustup component add llvm-tools-preview
```

Collect coverage for either Rust test target or both:

```sh
make test COVERAGE=1
make test-contract COVERAGE=1
make test-full
```

`test-full` runs both Rust suites and merges their coverage separately for
readline and no-readline. Text summaries, HTML reports, and merged profile
files are under `/tmp/cadaver-rs-contract/coverage/merged` by default. Set
`COVERAGE_DIR` to change the coverage output path. Contract differences remain
visible, so `test-full` can return nonzero while still producing reports.

The targets write binaries and per-profile logs under
`/tmp/cadaver-rs-contract` by default. Set `CONTRACT_OUTPUT_DIR` to use another
location. The test runner only runs supplied binaries. It reports case results
and pass, fail, and timeout totals. A nonzero exit means a build or contract
check failed. The full matrix leaves behavior differences visible and does not
update fixtures.

See [`docs/cli-identity-map.md`](docs/cli-identity-map.md) for Rust-specific
identity choices and compatibility names.
