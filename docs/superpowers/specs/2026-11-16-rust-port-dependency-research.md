# Rust Port: Standard Library Gaps and Dependency Research

Status: research brief. No dependency choices are approved by this document.

## Purpose

List the cadaver behavior that Rust's standard library does not provide
on its own, and outline the dependency work needed for the Rust port. Use this
brief to assess dependencies separately from the implementation work.

"Standard library" here means the Rust `std` library. A dependency can use
unsafe internally. Project-owned Rust source must continue to forbid unsafe.

The Python contract suite is the behavior baseline. It contains 136 cases and
checks terminal output, exit status, input, and resulting local and remote
state. It does not assert exact HTTP request shapes.

## Build environments

- Build C reference binaries and capture fixtures in
  `cadaver-contract-debian:bookworm`.
- Build and run the Rust implementation in `rust:1.100-trixie`.
- Run contract cases serially. They share port `18080` and
  `/tmp/cadaver-contract`.
- Keep readline and no-readline behavior as separate Rust build profiles.

## What `std` can provide

- Parse process arguments with `std::env::args_os`.
- Read environment variables and rc files with `std::env` and `std::fs`.
- Parse command lines with project-owned Rust code.
- Read plain input with `std::io::Stdin::read_line`.
- Work with local paths and files using `std::path`, `std::fs`, and `std::io`.
- Launch the pager and editor with `std::process::Command`.
- Open plain TCP connections with `std::net::TcpStream`.

The standard library does not include an HTTP client. HTTP over plain TCP could
be implemented in project code, but that would require handling request and
response framing, streaming, redirects, proxies, authentication, and
cancellation. HTTPS still needs a TLS implementation.

URI parsing and percent escaping could also be implemented in project code.
The standard library has no URL type. That work needs focused tests for escaped
UTF-8 paths, native paths, absolute URLs, and URI references.

## Functionality that needs more than `std`

### WebDAV HTTP transport

The client needs custom WebDAV methods, request headers and bodies, streamed
uploads and downloads, response status and headers, redirects, reconnects,
resume requests, proxy support, authentication retries, and cancellation.

The command loop is synchronous. A blocking client is likely the simpler fit.
An async client remains an option if it gives needed streaming or cancellation
behavior. Compare the resolved dependency trees and test the same contract
features for both approaches.

Relevant cases include `open-close-success`, `get-put-transfer`,
`get-reconnect`, `get-cancel`, `proxy-flag`, `proxy-long`,
`system-proxy-option`, `auth-retry`, `auth-upload-retry`, and `server-errors`.

### TLS and client certificates

The client needs certificate verification, a prompt to accept or reject a
server certificate, hostname mismatch reporting, client certificates, and
encrypted client key handling. Proxy connections and authentication retries
must continue to work with TLS.

Test at least `tls-cert-mismatch`, `tls-cert-no-identity`, `tls-cert-reject`,
`client-cert-invalid`, `client-cert-encrypted`, and
`client-cert-uri-encrypted`. Check whether a candidate supports the encrypted
certificate formats used by these cases. Do not assume TLS support implies
client-certificate support.

### XML responses

The WebDAV server responses use XML namespaces. The client must parse
multistatus properties, lock discovery, SEARCH results, and DeltaV reports. It
must also preserve the contract behavior for malformed or incomplete responses.

The `xml` 1.4.0 event parser passed a preliminary cargo-geiger scan with no
unsafe code in its resolved graph. This is a candidate, not a final choice.
`roxmltree` and `quick-xml` are alternatives to compare for parsing needs,
maintenance, and dependency size.

Relevant cases include `property-commands`, `property-errors`,
`propfind-status-errors`, `lock-commands`, `search-commands`,
`search-malformed-response`, `version-commands`, and `version-malformed-report`.

### URL and path handling

Keep escaped URI paths distinct from local paths. Preserve non-ASCII names,
percent escapes, base URL handling, ports, and redirects. The `url` crate is an
option. A small parser and encoder using `std` is also possible if its scope is
kept narrow and contract-tested.

Relevant cases include `invalid-native-character`, `cd-mismatched-href`,
`copy-redirected-collection`, `remote-glob`, `remote-glob-nested`, and
`remote-glob-short-href`.

### Readline-style input and completion

The readline profile needs command editing, prompt handling, and completion for
commands, local paths, and remote resources. Plain `read_line` input does not
provide raw key events or completion.

`rustyline` and `reedline` are line-editor candidates. `ratatui` draws terminal
interfaces but does not provide readline-style editing. Its input example
handles keys and maintains the text itself. A TUI backend still needs to read
terminal events and restore terminal mode.

Relevant cases include `readline-prompt`, `remote-completion`, `input-echo`,
`blank-command`, and `eof`.

### Signal handling

The standard library has no API for installing a Unix signal handler. The
client needs the command loop to handle SIGINT during glob expansion and to
preserve the expected status and output when interrupted.

Relevant cases include `signal-interrupt`, `signal-connected`, and
`remote-glob-interrupt`. Pager child handling is covered by
`pager-signal-recover`.

### HTTP dates

The standard library provides `SystemTime`, but no general HTTP-date parser or
calendar formatter. Listing output needs the contract's date and time behavior.
Compare a small parser for the formats used by WebDAV responses with a date/time
crate.

Relevant cases include `ls-recent-time` and `ls-unknown-time`.

## Candidate findings so far

These findings came from temporary audit projects. They are not dependencies
of the Rust port.

- `ureq`, `http_req`, and `minreq` provide blocking HTTP options. Their TLS
  dependency trees include unsafe code, including rustls, crypto, and platform
  support crates.
- Async `reqwest` brings Hyper and Tokio. Its TLS and platform dependencies
  also include unsafe code. Async does not remove the TLS or terminal gaps.
- `reedline` and `rustyline` are line-editor options. Their terminal backends
  and signal support bring dependencies that use unsafe code.
- Ratatui's rendering crates showed no unsafe in the direct source scan, but a
  usable input backend is still needed. Ratatui is not a line editor.
- `embedded-tls` has unsafe code in its source and describes itself as a work
  in progress. Its low-level API would also require a separate HTTP client.
- `xml` 1.4.0 is the only candidate so far that passed a full resolved-graph
  cargo-geiger scan with zero unsafe code.

Unsafe code in third-party dependencies is allowed by the user's latest
instruction. Project-owned Rust code must use `unsafe_code = "forbid"`. Audit
each selected dependency graph, including build, test, optional-feature, and
target-specific dependencies. Record the findings before adding the dependency
to the Rust port.

## Separate dependency review

For each dependency set under consideration, record:

- The crate versions and enabled features.
- Which contract behaviors each crate supplies.
- Support for custom WebDAV methods, body streaming, proxies, and auth retries.
- TLS verification prompts and encrypted client certificate support.
- Terminal editing, completion, signal behavior, and terminal restoration.
- The full resolved dependency tree, including build and test dependencies.
- Unsafe code found by cargo-geiger and source review.
- License, maintenance, Rust version, platform, and runtime requirements.
- Contract cases that pass and known gaps.

Keep this review separate from implementation until a dependency set covers the
required behaviors. Do not change the C fixtures to fit a Rust library.
