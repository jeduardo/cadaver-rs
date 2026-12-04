# Phase 7 CI and release design

## Intent

Prepare `cadaver-rs` for ongoing development and public releases. CI should
exercise the existing Rust and contract tests on Linux and macOS. Releases
should be versioned with release-please and include usable binary archives.

## Current state

- The repository contains one Rust binary package, currently version
  `0.28.0`, matching the upstream C project. It has no Rust release tags.
- `make test` tests the readline and no-readline builds.
- `make test-contract` runs the Rust contract matrix. The Python helper suite
  includes a separate C profile build test in `test_build_profiles.py`.
- `make test-full` gathers unit and contract coverage for both readline modes.
  The coverage helper currently writes LLVM summaries and HTML reports, but no
  LCOV file for an upload service.
- The commit history follows Conventional Commit prefixes. There are no tags
  or GitHub releases. The bootstrap point is
  `21011284900259dc519862d48d16e8440cba7453`.
- The project uses OpenSSL for client certificate handling. The local binary
  links to the installed OpenSSL library.

## Goals

- Run formatting, lint, Rust tests, Python helper tests, and Rust contract
  tests for pull requests and pushes to `main` on Linux and macOS.
- Upload combined Rust coverage from Linux to Codecov.
- Use release-please to propose version and changelog updates from conventional
  commits, then publish GitHub releases with downloadable archives.
- Provide Linux x86_64 and macOS x86_64 and arm64 release archives. Vendor
  OpenSSL in release builds so users do not need a separate OpenSSL install.
- Add a CI badge, weekly Cargo and GitHub Actions Dependabot updates, and a
  GPL-2.0-or-later license declaration and license file.
- Version the Rust project independently from the C project and note in the
  README that it was ported from Cadaver `0.28.0`.

## Non-goals

- Windows CI or release archives in this pass.
- Publishing the package to crates.io, installers, package-manager formulas,
  release signing, or changes to the C submodule or C source.
- Changing test behavior or C fixtures. Rust macOS fixtures may be updated
  for the stable contract path alias required by CI.

## Approaches considered

### Release automation credentials

1. Use the built-in `GITHUB_TOKEN` and run release-please, CI, and release
   packaging in one workflow. This avoids extra credentials and lets release
   jobs use release-please outputs. GitHub does not start new workflow runs for
   events created with this token. The generated release PR therefore will not
   get its own CI run. Merging it starts CI on `main`, and release-please runs
   only after those checks pass.
2. Use a GitHub App token or fine-grained PAT for release-please. This lets
   GitHub start CI for the generated release PR before it is merged, but needs
   repository credentials and their ongoing management.

The selected approach is option 1. Release packaging runs as later jobs in the
same workflow, rather than a separate tag-triggered workflow.

### Rust versioning

1. Carry forward upstream's `0.28.0` version. This keeps the original version
   number but could suggest Rust releases track the C project.
2. Start an independent Rust version history at `0.1.0` and document the C
   project's version as porting history in the README.

The selected approach is option 2. The Rust version and release tags will be
independent from the C project's version.

## Design

### CI

A GitHub Actions workflow runs for pull requests and pushes to `main`. Linux
and macOS jobs run `cargo fmt --check`, Clippy, `make test`, Python helper
tests, and the Rust-only `make test-contract` matrix. The Python tests exclude
`test_build_profiles.py`, which configures and builds the C client. CI gives
the contract runner a stable path alias for each platform and normalizes both
to `/work/tests/contract`. Update only the Rust macOS fixtures that depend on
the alias. The contract tests use Unix PTYs and remain out of the Windows
scope.

A Linux coverage job installs `cargo-llvm-cov` and the matching LLVM tools,
then runs `make test-full`. Extend the coverage helper to export LCOV for both
readline profiles and upload those files to Codecov. The upload uses a
`CODECOV_TOKEN` repository secret. Coverage upload is separate from the test
jobs and does not gate releases.

### Release management

Use release-please manifest mode for the root Rust package. Reset the Rust
package and manifest versions to `0.1.0`, use the `rust` release type, and set
the bootstrap SHA to the current `main` commit above. This avoids treating the
migration history as unreleased changelog input. Release-please opens or
updates its release PR on pushes to `main`.

The workflow uses the built-in `GITHUB_TOKEN`. Its release-please job runs
only after the Linux and macOS test jobs pass. Configure release-please to
create a draft release. Later jobs in the same workflow build the archives,
attach them and the checksum file, then publish the release. The repository
must allow GitHub Actions to create pull requests.

If an archive build or upload fails, the draft stays unpublished and failed
jobs can be rerun. If the release needs code changes, discard the draft before
creating a new release.

### Release archives

Build release binaries for `x86_64-unknown-linux-gnu`, `x86_64-apple-darwin`,
and `aarch64-apple-darwin`. Enable a Cargo feature that forwards to
`openssl/vendored` for these builds. Package each binary as a `tar.gz` archive
with the README and license. Attach all archives and a SHA-256 checksum file
to the GitHub release.

### Repository metadata

Add a CI status badge to `README.md`. Add a note that the Rust client was
ported from Cadaver `0.28.0`. Add weekly Dependabot updates for Cargo and
GitHub Actions. Add the GNU GPL version 2 or later text as `LICENSE` and set
Cargo package metadata to `GPL-2.0-or-later`.

## Constraints

Keep the existing worktree, Python caches, and unrelated files intact. Do not
modify C source or `upstream/cadaver`. Do not push changes. Do not use the
existing debug binary as a release artifact.

## Remaining implementation choices

The implementer may choose exact GitHub Actions versions, runner labels,
archive naming, and the LCOV export details. Use least-privilege workflow
permissions. Keep the test and release jobs understandable and avoid adding
release tools beyond release-please and the existing Rust toolchain.
