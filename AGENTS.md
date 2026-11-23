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

Build and test both readline configurations with Cargo:

```sh
cargo build --locked
cargo test --locked
cargo test --locked --no-default-features
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
```

The contract matrix needs the C submodule and a working C build toolchain.
It builds from a temporary copy and applies its patch there:

```sh
git submodule update --init --recursive
python3 -m unittest discover -s tests/contract -v
python3 tests/contract/run_matrix.py \
  --output-dir /tmp/cadaver-rs-contract
```

The matrix builds C from a temporary copy and does not change the submodule.
It reports output differences instead of hiding them in shared fixtures. A
nonzero exit means one or more contract checks failed.
