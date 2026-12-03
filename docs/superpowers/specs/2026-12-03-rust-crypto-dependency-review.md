# Rust crypto dependency review

This audit was done in a temporary Cargo project under `/tmp`. No project
manifest or source was changed. The project baseline `make test` passed before
the audit.

## Candidate versions and features

- `crown 0.31.1`, features `alloc`, license Apache-2.0. This parses PKCS#12
  and decrypts its encrypted key bag. Its optional `asm`, `cuda`, and
  `bindgen` features are disabled. The default `std`, `password`, and
  `marshal` features are also disabled.
- `pkcs8 0.11.0`, features `encryption` and `pem`, license Apache-2.0 OR MIT.
  Cargo resolves `pkcs5 0.8.1` for PBES2 support.
- `rustls-pemfile 2.2.0`, default `std` feature, license Apache-2.0 OR ISC OR
  MIT. It extracts the certificate from the combined PEM fixture.
- `x509-parser 0.18.1`, no features, license MIT OR Apache-2.0. Signature
  verification features `verify` and `verify-aws` are disabled. The existing
  rustls platform verifier remains responsible for trust checks.
- `sha2 0.11.3`, no features, license MIT OR Apache-2.0.

The project declares Rust 1.100. The highest candidate MSRV is Rust 1.88 for
`sha2`, so these versions meet the project's MSRV.

## Fixture checks

`openssl pkcs12 -in client-encrypted.p12 -info -noout -passin pass:secret`
reported a SHA-256 MAC and a PBES2 key bag using PBKDF2-HMAC-SHA256 and
AES-256-CBC. The candidate program parsed the PFX, verified its MAC with
`secret`, decoded one certificate bag, and decrypted its private key to 1217
DER bytes.

The PEM fixture contains a `CERTIFICATE` block followed by an
`ENCRYPTED PRIVATE KEY` block. `pkcs8::PrivateKeyInfo::from_pkcs8_encrypted_pem`
rejects the full combined file with `PostEncapsulationBoundary`. It succeeds
when given only the encrypted private-key block and the existing `secret`
password. The decrypted private key contains 1191 bytes. `rustls-pemfile`
extracts the certificate, and `x509-parser` reads its subject as
`CN=Contract Client`.

The production code must isolate the encrypted key block before calling the
PKCS#8 decoder. It must report missing or repeated key blocks as errors.

The probe compiled and ran successfully with the selected features. Its output
is in `.superpowers/sdd/2026-12-03-pure-rust-crypto/task-1-cargo-run-alloc.log`.

## Native dependencies and unsafe code

`cargo tree --edges normal` for the selected graph contains no OpenSSL,
`ring`, `aws-lc-rs`, `cc`, `cmake`, or `bindgen` package. The graph has no
selected build-dependency packages. `crown` has a build script, but its
optional assembly, CUDA, and bindgen features are disabled. `libc` appears
through `cpufeatures` for CPU feature detection. The selected graph therefore
does not add an OpenSSL library or native crypto build step. This does not
mean the dependency source is free of unsafe code or architecture-specific
implementations.

`cargo-geiger 0.14.0` was installed under `/tmp` and run as follows:

```sh
cargo-geiger --manifest-path /tmp/cadaver-rust-crypto-audit.J3wbaG/Cargo.toml \
  --all-targets --build-dependencies --quiet --color never \
  --output-format Utf8
```

The command returned 1 after reporting unsafe code and 111 warnings. The
scratch crate itself reported no unsafe code. `crown 0.31.1` reported 2 of 6
unsafe functions, 60 of 1307 unsafe expressions, and 0 of 4 unsafe methods in
its source scan. Other dependencies also contain unsafe code, including
`bytes`, `cpufeatures`, and `zeroize`. The tool also reported files it could
not scan.

A source search found architecture-specific AES and assembly wrappers in
`crown`. The PKCS#12 parser and PBE entry points do not contain explicit
`unsafe` blocks, but they call the crate's crypto implementations. This audit
did not manually verify all of those implementations. Keep this risk visible
in implementation review. Do not describe the whole dependency graph as
unsafe-free.

The complete audit output is in
`.superpowers/sdd/2026-12-03-pure-rust-crypto/task-1-cargo-geiger-alloc.txt`.
The first probe, before narrowing the `crown` features to `alloc`, is also
retained as `task-1-cargo-geiger.txt`.

## Outcome

All five candidates built in the scratch project. `crown` and `pkcs8` read the
existing PFX and PEM fixtures with their existing password. No candidate was
rejected for build or fixture compatibility. Use the versions and features
above for implementation, while retaining the unsafe-code finding for final
review.

## Traditional encrypted PEM candidates

The additional pure-Rust candidates were checked in the temporary project
`.superpowers/sdd/2026-12-03-pure-rust-crypto/legacy-audit`:

- `pem 4.0.0`, default `std` feature, MIT, Rust 1.71. It parses both legacy
  headers and returns their values. Its source denies unsafe code.
- `md-5 0.11.0`, default `alloc` and `oid` features, MIT OR Apache-2.0,
  Rust 1.85.
- `aes 0.9.4`, no optional features enabled, MIT OR Apache-2.0, Rust 1.89.
  It contains unsafe architecture-specific implementations.
- `des 0.9.0`, no optional features enabled, MIT OR Apache-2.0, Rust 1.85.
- `cbc 0.2.1`, default `block-padding` feature, MIT OR Apache-2.0,
  Rust 1.85.
- `zeroize 1.9.1`, default `alloc` feature, Apache-2.0 OR MIT, Rust 1.85.
  It uses unsafe volatile writes for clearing memory.

The scratch crate compiled and its header test passed. `cargo tree --edges
normal,build --target all` showed no native build dependencies. AES brings in
`cpufeatures` and `libc` for runtime feature detection. The selected candidate
MSRV is below the project's Rust 1.100 MSRV. All licenses are compatible with
the project's GPL-2.0-or-later license.

`cargo-geiger 0.14.0` was later installed and run on the scratch project with
`--all-targets --build-dependencies`. The scratch crate itself had no reported
unsafe use. The scan found unsafe use in `aes`, `zeroize`, `cpufeatures`, and
transitive dependencies such as `libc`. It reported aggregate unsafe/total
counts of 4/104 functions, 434/1633 expressions, 6/15 impls, 1/1 traits, and
13/154 methods. The command returned 1 after reporting 10 unscanned README
files. Treat this as evidence that the candidate graph contains unsafe code,
not as an unsafe-free audit. Full output:
`.superpowers/sdd/2026-12-03-pure-rust-crypto/task-1-cargo-geiger-legacy.txt`.

OpenSSL 4.1.0 lists AES-128/192/256-CBC, DES-EDE-CBC, and DES-EDE3-CBC in the
default provider. DES-CBC requires the legacy provider. The local command
listed all six cipher names when both providers were enabled. The CI provider
setup was not checked on both runners, so use fixed encrypted PEM fixtures for
the supported cipher variants rather than generating them during tests.
