# Project metadata, version output, and release design

## Intent

Put the local checkout on the published `main` history, commit the pending
project documentation, and correct the first published release without changing
its `v0.2.0` version.

## Goals

- Preserve the pending documentation while updating local `main` to current
  `origin/main`.
- Add a Codecov badge beside the existing CI badge in `README.md`.
- Set the repository description to: “Interactive Rust command-line client for
  WebDAV, based on the original cadaver.”
- Set GitHub topics to `webdav`, `webdav-client`, `rust`, `cli`, and
  `file-transfer`.
- Make `cadaver-rs --version` report the Cargo package version.
- Name release archives from the release tag once, followed by the target.
- Republish the existing `cadaver-rs-v0.2.0` release with corrected assets and
  the tag pointing to the corrective source commit.
- Commit the reconciled docs and fixes locally before any remote update.
- Remove `tests/contract/__pycache__/`.

## Non-goals

- Change the upstream C client's version output or C contract fixtures.
- Modify C source, the C submodule, or release notes.
- Create a new `v0.2.1` release.

## Approaches

1. Commit on the existing local `main`. This keeps the current checkout as-is,
   but places the commit on history that predates the root-date rewrite and the
   published release.
2. Back up the current local branch and pending files, update local `main` to
   `origin/main`, then restore and reconcile only the intended changes. This
   makes the commits part of current published history while preserving the
   unrelated `Makefile` edit. This is the selected approach.
3. Create a new worktree from current `main` and transfer the changes there.
   This avoids changing the current branch, but leaves the requested local
   checkout on stale history.

## Version output

The Rust CLI currently hard-codes the upstream C version, `0.28`. Build its
version text from `CARGO_PKG_VERSION`, so it follows Release Please package
bumps. Keep the C contract fixtures at `cadaver 0.28`. Rust unit tests compare
the exact output to the compiled Cargo package version. Rust contract fixtures
use a version placeholder, and the Rust contract runner normalizes the package
version before comparison.

## Release republish

The Release Please tag already includes the project name. Build archive names
as `${TAG_NAME}-${BUILD_TARGET}.tar.gz`, producing names such as
`cadaver-rs-v0.2.0-aarch64-apple-darwin.tar.gz`.

Add a guarded manual dispatch to the CI release workflow. It accepts an existing
release tag, rebuilds and validates the three archives, removes assets with the
old duplicated prefix, and replaces the archive and checksum assets on the
existing release. The tag is moved to the corrective source commit. Preserve
the release name and notes.

## Constraints and choices

- The current local branch is `2101128`; current `origin/main` is `b7f7441`.
  Preserve the old branch with a local backup before moving it.
- Keep all pending documentation content. If files already exist on current
  `main`, compare and retain local differences.
- Keep the unrelated `Makefile` edit outside the commits.
- Remove only the Python cache the user approved removing.
- Verify changes and required CI before retagging and replacing published
  assets.
