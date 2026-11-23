# cadaver-rs

`cadaver-rs` is a Rust command-line client for WebDAV. This repository keeps
its source separate from the original C project. The pinned C source in
`upstream/cadaver` is used by the contract test matrix to compare both clients.

[Project repository](https://github.com/jeduardo/cadaver-rs)

## Clone and build

Clone with the C submodule initialized:

```sh
git clone --recurse-submodules https://github.com/jeduardo/cadaver-rs.git
cd cadaver-rs
cargo build --release --locked
```

For an existing checkout, initialize the submodule with:

```sh
git submodule update --init --recursive
```

The Rust client can be built without the C submodule. The submodule is needed
for the contract matrix.

## Run

Connect to a WebDAV server:

```sh
cargo run --release --locked -- https://webdav.example.test/
```

Replace the example URL with your server URL. To run the built executable
directly, use `target/release/cadaver-rs`.

The default build enables readline support. Build without it by passing
`--no-default-features` to Cargo.

## Tests

Run the Rust tests with and without readline support:

```sh
cargo test --locked
cargo test --locked --no-default-features
```

Run the contract test helpers:

```sh
python3 -m unittest discover -s tests/contract -v
```

The four-target contract matrix builds both clients with and without
readline support, then runs every contract case:

```sh
python3 tests/contract/run_matrix.py \
  --output-dir /tmp/cadaver-rs-contract
```

The matrix needs the C submodule, Python 3, Rust 1.100 or later, a C
compiler, Autotools, Make, `pkg-config`, and OpenSSL development files. It
reports each case and pass, fail, and timeout totals for each implementation
and readline profile. A nonzero exit can mean a build error or failed contract
checks. The matrix leaves differences visible and does not update fixtures.

See [`docs/cli-identity-map.md`](docs/cli-identity-map.md) for Rust-specific
identity choices and compatibility names.
