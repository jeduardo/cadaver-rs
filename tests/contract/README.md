# Contract suite

`cases.py` registers 136 CLI cases. The readline profile runs all 136. The
no-readline profile skips its single readline-only completion case and runs
135. The same cases run against Rust and the pinned C submodule.

## Run the suite

Use these Make targets from the repository root:

- `make test-contract` runs the Rust cases.
- `make test-contract-c` runs the C cases.
- `make test-contract-matrix` runs both clients with and without readline.
- `make test-full` runs the Rust unit and contract tests, then merges coverage.

Run the Python harness, server, and build helper tests with:

```sh
python3 -m unittest discover -s tests/contract -p 'test_*.py' -v
```

The repository [README](../../README.md) describes build requirements, output
directories, and coverage reports.

## Cases and fixtures

Each case defines its command line, input, environment, server setup, and
expected exit status. Cases may also check downloaded files, uploaded bytes,
and server state. The WebDAV server uses a dynamic loopback port. The runner
replaces the fixture port in case inputs and normalizes it in captured output.
Each case uses a unique temporary working directory. Captured output maps its
random path to `/tmp/cadaver-contract`, keeping fixtures stable. An interrupted
run may leave a `cadaver-contract-*` directory behind, but later runs use a new
one. The server handles requests on separate threads, so an idle keep-alive
connection cannot block shutdown.

Fixtures live under `fixtures`. The runner checks these paths in order:

1. `fixtures/rust/platform/<platform>/<profile>/<case>` for Rust-only
   platform output on Linux or macOS.
2. `fixtures/rust/<profile>/<case>` for Rust-specific output, such as identity.
3. `fixtures/platform/macos/<profile>/<case>` for the macOS baseline, usually
   captured from C.
4. `fixtures/<profile>/<case>` for readline or no-readline output.
5. `fixtures/common/<case>` for output shared by both profiles.

On macOS, `--update-fixtures` writes C output to a platform fixture when it
differs from the existing profile or common fixture. On Linux or macOS,
`--update-platform-fixtures` writes a Rust-only platform fixture. Capture C
output first where the C case completes. Normal runs do not change fixtures.
Review fixture updates before accepting them. C timeouts and other differences
remain visible.
