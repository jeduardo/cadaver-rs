# Pure Rust cryptography dependency design

## Intent

Remove OpenSSL from the Rust client's normal dependency graph and release
binaries. Keep the existing rustls HTTP/TLS path and preserve the client
certificate behavior covered by the contract suite.

## Current state

- `reqwest` uses rustls for HTTPS. OpenSSL is not the TLS transport.
- `session.rs` uses OpenSSL to read PKCS#12 and PEM identities, display X.509
  certificate fields, and calculate a certificate fingerprint.
- `local.rs` uses OpenSSL for SHA-256 while checking whether an edited file
  changed.
- Session unit tests use OpenSSL to create test certificates and PKCS#12
  files.
- The encrypted PKCS#12 fixture uses PBES2, PBKDF2-HMAC-SHA256, and
  AES-256-CBC. The encrypted PEM fixture uses encrypted PKCS#8. The previous
  OpenSSL reader also accepted traditional encrypted PEM keys marked with
  `Proc-Type: 4,ENCRYPTED`.
- The `p12` crate does not support the algorithms used by the PKCS#12 fixture.

## Goals

- Use Rust dependencies for production certificate parsing, key loading, and
  SHA-256 hashing.
- Preserve encrypted PKCS#12, encrypted PKCS#8 PEM, and traditional
  encrypted PEM using AES-128/192/256-CBC, DES-CBC, DES-EDE-CBC, or
  DES-EDE3-CBC.
- Match each PKCS#12 private key to its leaf certificate by public key. Use
  `localKeyId` only to prefer among cryptographically matching pairs.
- Send PKCS#12 certificates in issuer/subject order and omit unrelated bags.
- Preserve the current terminal prompts and password retry behavior.
- Keep rustls as the TLS implementation.
- Remove OpenSSL from normal dependencies and remove the release-only
  `vendored-openssl` feature and workflow flag.
- Keep OpenSSL as a dev dependency only if existing tests still need it to
  generate synthetic certificate inputs.
- Pin the Linux release runner and state the resulting glibc requirement.

## Approaches

1. Keep OpenSSL in production, include its Apache license in archives, and pin
   the Linux runner. This is the smallest change, but it does not meet the
   request for Rust implementations.
2. Replace production OpenSSL use with Rust crates, keeping OpenSSL only for
   test certificate generation. This removes OpenSSL from release binaries
   while avoiding a rewrite of test-only certificate builders. This is the
   selected approach.
3. Replace OpenSSL in production and tests. This removes OpenSSL from every
   Cargo target, but requires replacing existing test certificate generation
   and is not needed to build releases without OpenSSL.

## Design

Use `crown::pkcs12` to parse and decrypt PKCS#12 bags, `x509-parser` to read
certificate names, SANs, and validity times, `rustls-pemfile` and `pkcs8` for
PEM identities, and `sha2` for file and certificate fingerprints. Disable
optional certificate verification features that are not used. Audit the
resolved feature graph before adding these crates. Use the existing fixtures
to prove support for PBES2, PBKDF2-HMAC-SHA256, AES-256-CBC, encrypted PKCS#8,
certificate chains, and wrong passwords.

Parse traditional encrypted PEM with `pem`. Derive its key using
OpenSSL-compatible EVP_BytesToKey with MD5 and one iteration, then decrypt the
ciphertext with the IV from `DEK-Info`. Use `md-5`, `aes`, `des`, and `cbc` for
that compatibility path. Support AES-128/192/256-CBC, DES-CBC, DES-EDE-CBC,
and DES-EDE3-CBC. Treat this as read-only compatibility support.
Report other traditional PEM ciphers as unsupported and document conversion
to encrypted PKCS#8. Keep the existing two password attempts.

For each PKCS#12 private key, use the configured rustls signing provider to
check candidate certificates with `CertifiedKey::keys_match`. Prefer an exact
`localKeyId` match only after that check. Reject missing or ambiguous pairs
instead of selecting by bag order. Starting with the matched leaf, order
remaining certificates by issuer/subject names. Stop when no issuer is present,
reject ambiguous issuer matches, and omit unrelated certificates.

Keep OpenSSL under `[dev-dependencies]` only for test helpers that generate
synthetic certificates. Normal production builds and release archives must not
link OpenSSL. Remove `vendored-openssl` and its release build flag. The existing
rustls `ring` provider remains, so this removes OpenSSL rather than all native
or assembly code from the dependency graph.

Build the GNU/Linux release binary on Ubuntu 22.04 and document that it needs
glibc 2.35 or later. This makes the runtime floor explicit and avoids tying it
to `ubuntu-latest`.

## Constraints

- Do not modify C source or `upstream/cadaver`.
- Keep `unsafe_code = "forbid"` for project-owned Rust code.
- Preserve all existing client-certificate contract output and retry behavior.
- Reject traditional PEM ciphers outside the supported AES and DES set with a
  clear unsupported-cipher error.
- Do not push changes.
