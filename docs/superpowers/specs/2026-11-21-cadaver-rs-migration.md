# Phase 6: cadaver-rs Repository Migration

## Goal

Create a separate `cadaver-rs` repository for the Rust client, carry over the
41 project commits made after upstream C commit
`86572ccd422180f1926563c1f7e87027817543f5`, and keep the C client available as
a pinned submodule for comparison tests.

## Approved direction

- Start the `main` branch with new repository history. Do not import upstream C
  commits into the `cadaver-rs` commit graph.
- Recreate the 41 project commits after the C baseline in their original order.
  Keep their messages, authors, author dates, committer identities, and
  committer dates. Their hashes will change.
- Add `https://github.com/notroj/cadaver.git` as the `upstream/cadaver`
  submodule, pinned to `86572ccd422180f1926563c1f7e87027817543f5`.
- Leave the existing `notroj/cadaver` checkout unchanged. Do not push to either
  GitHub repository without a separate explicit request.

## Project identity

- Name the Rust package and executable `cadaver-rs`.
- Remove the Neon version line and old C project identity from Rust CLI output.
- Keep `.cadaverrc`, `.cadaver-locks`, and the WebDAV custom-property namespace
  unchanged for compatibility.
- Keep the C submodule's own source and CLI output unchanged. C contract output
  may contain the C project name and its Neon version. The Rust executable and
  root README must not identify themselves as Neon-based.
- Add a document mapping old C-specific identity strings to their Rust
  treatment. Mark compatibility paths separately from displayed messages.

## Test harness

- Build the C executable from `upstream/cadaver` and the Rust executable with
  Cargo.
- Run the shared contract cases against both implementations, with and without
  readline support.
- Keep C and Rust identity-specific fixture overrides separate. Do not change
  shared fixtures to hide behavior differences.
- Run every selected case and report all mismatches. Preserve the existing
  distinction between test failures and known C/Rust differences.

## README

Add a root `README.md` that explains what the Rust client is, how to build and
run it, how to initialize the C submodule, and how to run both contract suites.

## Acceptance criteria

- The new repository history has no upstream C commits as ancestors.
- Exactly the 41 project commits after the selected C baseline are recreated,
  in order, with original author and committer dates and identities.
- The C submodule points to the selected upstream commit and can be initialized
  recursively.
- Cargo builds an executable named `cadaver-rs`; its CLI output contains no
  Neon version line.
- The contract matrix runs all cases against C and Rust in both readline
  profiles and reports each implementation's results.
- The README documents build, run, submodule setup, and contract tests.
- No files in the original checkout are changed, and nothing is pushed.
