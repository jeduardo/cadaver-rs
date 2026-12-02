# Phase 7 CI and Release Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use
> superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use
> checkbox (`- [ ]`) syntax for tracking.

**Goal:** Prepare `cadaver-rs` for development and releases with Linux and
macOS CI, Codecov, release-please, binary archives, Dependabot, and GPL
metadata.

**Architecture:** Keep CI, release-please, and release packaging in one
GitHub Actions workflow. CI tests gate the release-please job. Release-please
creates a draft release, later jobs attach target archives and checksums, and
a final job publishes it. Extend the existing LLVM coverage helper to export
LCOV for Codecov.

**Tech Stack:** Rust and Cargo, Python unittest, GitHub Actions,
release-please, Codecov, Dependabot.

**Spec:** `docs/superpowers/specs/2026-12-02-phase-7-ci-release-design.md`

## Files and responsibilities

- `Cargo.toml` and `Cargo.lock`: independent Rust version, license metadata,
  and the release-only vendored OpenSSL feature.
- `LICENSE`: GPL version 2 license text, matching the upstream grant of
  version 2 or later.
- `README.md`: porting history note and CI badge.
- `tests/contract/coverage.py` and `tests/contract/test_coverage.py`: LCOV
  export and tests for both coverage profiles.
- `tests/contract/test_release_config.py`: checks release-please config values.
- `.github/workflows/ci.yml`: Linux and macOS tests, Linux coverage,
  release-please, archive builds, and draft publication.
- `.release-please-config.json` and `.release-please-manifest.json`:
  release-please settings for the root Rust package.
- `.github/dependabot.yml`: weekly Cargo and GitHub Actions updates.

## Global Constraints

- The Rust package and manifest start at version `0.1.0`. Rust versions and
  release tags are independent from Cadaver's version.
- Document that the Rust client was ported from Cadaver `0.28.0`.
- CI and release targets are Linux x86_64, macOS x86_64, and macOS arm64.
  Windows is out of scope.
- Release builds use a Cargo feature that forwards to `openssl/vendored`.
- Use the built-in `GITHUB_TOKEN`. Generated release PRs do not receive CI
  runs. CI must pass on the merge push before release-please runs.
- Keep each GitHub release in draft until its archives and checksums are
  attached. Failed build or upload jobs must not publish it.
- Coverage upload uses the `CODECOV_TOKEN` secret and does not gate releases.
- Do not publish to crates.io, add installers or package-manager formulas,
  sign releases, modify C source, or modify `upstream/cadaver`.
- Preserve unrelated work and Python caches. Do not push changes.

## Review Focus

- A forked pull request has no `CODECOV_TOKEN`. Coverage upload must not fail
  CI. Verify the upload step is non-blocking in the workflow.
- LLVM fails while exporting LCOV. The merge command must return nonzero and
  must not leave a usable partial report. Cover this in the coverage tests.
- A main push creates no release. Archive and publish jobs must be skipped.
  Check the release-created job condition and validate workflow syntax.
- One archive target fails or an asset upload fails. The draft must remain
  unpublished. Check that publication depends on every archive and upload job.
- A release PR is merged after being created with `GITHUB_TOKEN`. The merge
  push must run CI before release-please. Check job dependencies and triggers.

---

### Task 1: Set independent Rust version and license metadata

**Files:**
- Modify: `Cargo.toml`
- Modify: `Cargo.lock`
- Create: `LICENSE`
- Modify: `README.md`

**Interfaces:**
- Produces package version `0.1.0` and license identifier
  `GPL-2.0-or-later` for later CI and release jobs.

- [ ] Set the Cargo package version to `0.1.0` and add
  `license = "GPL-2.0-or-later"`.
- [ ] Add the GPL version 2 license text to `LICENSE`, consistent with the
  source project's version 2 or later grant.
- [ ] Add a short README note that `cadaver-rs` was ported from Cadaver
  `0.28.0`.
- [ ] Run `cargo check` to update the root package entry in `Cargo.lock`.
- [ ] Run `cargo metadata --locked --no-deps --format-version 1` and verify
  that the package reports version `0.1.0` and license
  `GPL-2.0-or-later`.
- [ ] Run `make test`.
- [ ] Commit the metadata and license changes.

### Task 2: Export LCOV from the existing coverage merge

**Files:**
- Modify: `tests/contract/coverage.py`
- Test: `tests/contract/test_coverage.py`

**Interfaces:**
- The `merge` command writes `lcov.info` beside `merged.profdata`,
  `summary.txt`, and the HTML report for each profile.
- `make test-full` produces separate LCOV files for `readline` and
  `no-readline` under the configured coverage directory.

- [ ] Add a test that expects the merge command to invoke `llvm-cov export`
  with LCOV format and write its output to `lcov.info`.
- [ ] Run `python3 -m unittest discover -s tests/contract -p
  'test_coverage.py' -v` and confirm the new test fails because no LCOV
  export exists.
- [ ] Add LCOV export to `merge_profiles` in `coverage.py`. Capture the
  command's output, write it to `lcov.info`, and return a nonzero status if
  export fails.
- [ ] Add or update a test for an `llvm-cov` export failure. Confirm the
  merge command returns nonzero and does not leave a usable partial LCOV file.
- [ ] Run `python3 -m unittest discover -s tests/contract -p
  'test_coverage.py' -v`.
- [ ] Run Python helper tests except the C-only build profile module:

  ```sh
  set -e
  for suite in test_contract.py test_coverage.py test_harness.py \
      test_run_matrix.py test_webdav_server.py; do
    python3 -m unittest discover -s tests/contract -p "$suite" -v
  done
  ```

- [ ] Commit the coverage helper and tests.

### Task 3: Add Linux and macOS CI with Codecov

**Files:**
- Create: `.github/workflows/ci.yml`
- Modify: `README.md`
- Modify: `tests/contract/run.py` and its unit tests
- Modify: affected Rust macOS contract fixtures

**Interfaces:**
- The `test` job matrix runs on `ubuntu-latest` and `macos-latest`.
- The coverage job uploads the LCOV files created by Task 2.
- The workflow name is `CI`, used by the README badge and release plan.

- [ ] Add a `pull_request` trigger and a `push` trigger for `main`.
- [ ] Add a Linux and macOS test matrix with stable Rust, `rustfmt`, and
  `clippy` components.
- [ ] Create a stable contract path alias for each runner. Use
  `/work/tests/contract` on Linux and
  `/tmp/cadaver-rs-contract/contract` on macOS. Set
  `CADAVER_CONTRACT_DIR` to that alias and keep
  `CADAVER_CONTRACT_PATH_PREFIX=/work/tests/contract` on both platforms.
  Update `run.py` to read these variables.
- [ ] Update only affected Rust macOS snapshots, using
  `/work/tests/contract` as the normalized contract path. Do not change C
  fixtures or run C build tests.
- [ ] Run these commands in each matrix job:

  ```sh
  cargo fmt --check
  cargo clippy --all-targets --locked -- -D warnings
  make test
  make test-contract
  ```
- [ ] Run the Python helper modules except `test_build_profiles.py`, which
  builds the C client:

  ```sh
  set -e
  for suite in test_contract.py test_coverage.py test_harness.py \
      test_run_matrix.py test_webdav_server.py; do
    python3 -m unittest discover -s tests/contract -p "$suite" -v
  done
  ```
- [ ] Add a Linux coverage job that installs `cargo-llvm-cov` and
  `llvm-tools-preview`, creates the `/work/tests/contract` alias, and runs
  `make test-full` with coverage output under
  `${{ runner.temp }}/cadaver-rs-contract`.
- [ ] Upload the readline and no-readline LCOV files to Codecov using
  `secrets.CODECOV_TOKEN`. Set the upload step to fail without failing the
  job, so forks without the secret can still run tests.
- [ ] Set workflow permissions to read-only by default.
- [ ] Add the `CI` workflow badge for branch `main` to `README.md`.
- [ ] Validate the workflow with `actionlint .github/workflows/ci.yml`.
- [ ] Run the CI commands locally on the available macOS host with the
  stable macOS contract path alias.
- [ ] Commit the workflow and README badge.

### Task 4: Add release-please and draft binary releases

**Files:**
- Create: `.release-please-config.json`
- Create: `.release-please-manifest.json`
- Modify: `.github/workflows/ci.yml`
- Modify: `Cargo.toml` and `Cargo.lock`
- Test: `tests/contract/test_release_config.py`

**Interfaces:**
- Release-please uses manifest mode for package path `.` with release type
  `rust`, version `0.1.0`, and bootstrap SHA
  `21011284900259dc519862d48d16e8440cba7453`.
- The release-please job exposes `release_created` and `tag_name` to later
  jobs.
- The `vendored-openssl` Cargo feature forwards to `openssl/vendored`.

- [ ] Add `test_release_config.py` to parse both release-please JSON files
  and check the root package path, Rust release type, draft setting,
  bootstrap SHA, and starting version.
- [ ] Run `python3 -m unittest discover -s tests/contract -p
  'test_release_config.py' -v` and confirm it fails before the release-
  please files exist.
- [ ] Add release-please config and manifest files with the values above.
- [ ] Add `test_release_config.py` to the CI Python helper loop.
- [ ] Add `vendored-openssl = ["openssl/vendored"]` to Cargo features.
- [ ] Run `cargo check --features vendored-openssl` to update `Cargo.lock`.
- [ ] Run the config test and
  `cargo build --release --locked --features vendored-openssl`.
- [ ] Add a release-please job to `ci.yml` that runs only on pushes to
  `main`, depends on the Linux and macOS test jobs, and uses the built-in
  token with `contents`, `issues`, and `pull-requests` write permission.
- [ ] Configure release-please to create a draft GitHub release. Export its
  release-created flag and tag name as job outputs.
- [ ] Add a Linux release build for
  `x86_64-unknown-linux-gnu`, and native macOS release builds for
  `x86_64-apple-darwin` and `aarch64-apple-darwin`. Use
  `macos-15-intel` for x86_64 and `macos-15` for arm64. Build with
  `--release --locked --features vendored-openssl`.
- [ ] Package each target binary with `README.md` and `LICENSE` as a `.tar.gz`
  archive. Upload each archive as a workflow artifact.
- [ ] Add a final release job that waits for all target builds, downloads the
  archives, creates `SHA256SUMS.txt`, checks each archive with `tar -tzf`,
  verifies checksums with `sha256sum -c`, uploads the files to the draft, and
  publishes the release.
- [ ] Make release build and publish jobs conditional on
  `release_created == 'true'`. Use `--clobber` for asset uploads so failed
  uploads can be retried. Do not publish if any target build or upload fails.
- [ ] Use least-privilege permissions on release jobs and validate the
  workflow with `actionlint .github/workflows/ci.yml`.
- [ ] Run `cargo fmt --check`,
  `cargo clippy --all-targets --locked -- -D warnings`, and
  `make test`.
- [ ] Commit the release config and workflow changes.

### Task 5: Add weekly Dependabot updates

**Files:**
- Create: `.github/dependabot.yml`

**Interfaces:**
- Dependabot checks Cargo and GitHub Actions in the repository root once a
  week.

- [ ] Add weekly `cargo` and `github-actions` update entries for directory
  `/`.
- [ ] Run `ruby -e 'require "yaml"; YAML.parse_file(".github/dependabot.yml")'`
  and verify both ecosystems and weekly intervals are present.
- [ ] Commit the Dependabot config.

### Task 6: Run final verification

**Files:**
- Verify all files listed above.

- [ ] Run `cargo fmt --check`.
- [ ] Run `cargo clippy --all-targets --locked -- -D warnings`.
- [ ] Run `make test`.
- [ ] Run the Python helper modules listed in Task 3 plus
  `test_release_config.py`, excluding `test_build_profiles.py`.
- [ ] Run `make test-contract`.
- [ ] Run `make test-full` and verify both LCOV files exist and contain
  `SF:` source records.
- [ ] Run `actionlint .github/workflows/ci.yml`.
- [ ] Run `git diff --check` and confirm no C source or
  `upstream/cadaver` files changed.
- [ ] Confirm the repository has a `CODECOV_TOKEN` secret and allows GitHub
  Actions to create pull requests. These settings are managed on GitHub.
