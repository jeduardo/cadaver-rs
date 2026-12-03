# Pure Rust cryptography implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use
> superpowers:executing-plans to implement this plan task-by-task. Steps use
> checkbox (`- [ ]`) syntax for tracking.

**Goal:** Remove OpenSSL from normal Rust dependencies while preserving client
identity selection, certificate chain order, and supported legacy encrypted
PEM behavior.

**Architecture:** Keep reqwest and rustls for HTTPS. Use Rust crates for
certificate parsing, key loading, hashing, and traditional encrypted PEM
decryption. Select PKCS#12 identities by key and certificate public-key match,
then order their chain by issuer and subject names.

**Tech Stack:** Rust, crown, rustls, x509-parser, pem, md-5, aes, des, cbc,
sha2, zeroize, OpenSSL dev dependency for test certificate generation.

**Spec:** `docs/superpowers/specs/2026-12-03-pure-rust-crypto-design.md`

## Global Constraints

- Keep `unsafe_code = "forbid"` for project-owned Rust code.
- The Rust MSRV is 1.100.
- OpenSSL must remain outside normal dependencies and release binaries.
- Preserve encrypted PKCS#12 and encrypted PKCS#8 PEM support.
- Support traditional encrypted PEM with AES-128/192/256-CBC, DES-CBC,
  DES-EDE-CBC, and DES-EDE3-CBC.
- Match PKCS#12 keys and leaf certificates by public key. Use `localKeyId`
  only to prefer among matching pairs.
- Send PKCS#12 certificates in issuer/subject order. Omit unrelated
  certificates and reject ambiguous issuer matches.
- Do not modify C source or `upstream/cadaver`.
- Preserve `tests/contract/__pycache__/` and other unrelated files.
- Do not push changes.

## Review Focus

- PFX keys without a usable `localKeyId` must match the right certificate by
  public key. Test missing and unmatched IDs with reversed bag order.
- PFX files with mismatched or ambiguous identities must fail. Test those
  cases rather than checking only that loading returned a value.
- PFX chains in a different bag order must be presented in issuer order.
  Test unrelated certificates and ambiguous issuer names.
- Traditional encrypted PEM with every supported cipher must decrypt. Test a
  wrong password followed by the right password and two wrong passwords.
- Malformed headers and unsupported ciphers must return a clear error without
  panicking or prompting for an unusable cipher.

---

### Task 1: Audit legacy PEM dependencies

**Files:**
- Modify: `docs/superpowers/specs/2026-12-03-rust-crypto-dependency-review.md`

**Interfaces:**
- Produces the audited versions and feature settings for the legacy PEM
  implementation in Task 4.

- [x] Audit `crown`, `pkcs8`, `rustls-pemfile`, `x509-parser`, and `sha2`.
- [x] Audit `pem 4.0.0`, `md-5 0.11.0`, `aes 0.9.4`, `des 0.9.0`,
  `cbc 0.2.1`, and `zeroize 1.9.1` for licenses, MSRV, enabled features,
  native build steps, and unsafe-code findings.
- [x] Confirm `pem` parses traditional PEM headers and preserves
  `Proc-Type` and `DEK-Info` values.
- [x] Record local cipher availability and the need for checked-in encrypted
  test fixtures because CI provider setup was not checked on both runners.

### Task 2: Replace production OpenSSL identity handling

**Files:**
- Modify: `Cargo.toml`
- Modify: `Cargo.lock`
- Modify: `src/session.rs`
- Test: `src/session.rs`
- Test: `tests/contract/test_release_config.py`

**Interfaces:**
- `load_client_identity` continues to return a certificate chain and a rustls
  `PrivateKeyDer`.
- `certificate_prompt` preserves displayed names, dates, SHA-256 digest, and
  terminal-control escaping.

- [x] Add migration tests for the existing encrypted PFX and encrypted PKCS#8
  PEM fixtures, including friendly names, chain contents, and password retry.
- [x] Add the release-config test that excludes OpenSSL from normal
  dependencies and removes `vendored-openssl`.
- [x] Replace production OpenSSL parsing, X.509 display, and SHA-256 use with
  Rust dependencies. Keep OpenSSL as a dev dependency for test generation.
- [x] Verify normal dependency trees and native release-binary linkage do not
  include OpenSSL.

### Task 3: Match PKCS#12 identities and order certificate chains

**Files:**
- Modify: `src/session.rs`
- Test: `src/session.rs`

**Interfaces:**
- `client_identity_from_pkcs12_bags` returns a matching certificate chain and
  private key or a `SessionError::Request` when no unique identity exists.
- Use rustls's configured key provider and `CertifiedKey::keys_match()` to
  compare the private key's SubjectPublicKeyInfo with candidate certificates.

- [x] Add `pkcs12_identity_matches_key_when_local_key_ids_are_missing` and
  `pkcs12_identity_matches_key_when_local_key_ids_are_unmatched`. Reverse key
  and certificate bag order and assert the returned identity's keys match.
- [x] Add `pkcs12_identity_does_not_trust_local_key_id_without_key_match`.
  Give the key an ID that matches a certificate with the wrong public key, and
  assert the actual matching certificate is selected.
- [x] Run each focused test and confirm it fails against the bag-order
  fallback.
- [x] Add `pkcs12_identity_rejects_mismatched_key_and_certificate` and
  `pkcs12_identity_rejects_ambiguous_key_certificate_pairs`. Assert both
  return an error.
- [x] Add `pkcs12_identity_orders_certificate_chain_by_issuer` with a leaf,
  intermediate, and root stored out of order. Assert the output order.
- [x] Add `pkcs12_identity_omits_unrelated_certificates` and
  `pkcs12_identity_rejects_ambiguous_issuer`. Assert the unrelated certificate
  is absent and the ambiguous chain returns an error.
- [x] Test issuer and subject names encoded as PrintableString, UTF8String,
  BMPString, and UniversalString.
- [x] Confirm the identity, chain-ordering, and alternate name-encoding tests
  fail against the previous behavior.
- [x] Implement key matching with `CertifiedKey::keys_match()`. Prefer an
  exact `localKeyId` only among cryptographically matching pairs. Reject
  missing or ambiguous matches instead of choosing index zero.
- [x] Order the selected chain by normalized issuer/subject names. Include a
  matching self-signed root, stop when the chain ends, reject ambiguous issuers,
  and omit unrelated certificates.
- [x] Run the focused PKCS#12 tests and `cargo test --lib`.

### Task 4: Restore traditional encrypted PEM support

**Files:**
- Modify: `Cargo.toml`
- Modify: `Cargo.lock`
- Modify: `src/session.rs`
- Modify: `README.md`
- Test: `src/session.rs`
- Add: `tests/contract/fixtures/tls/client-legacy-encrypted-*.pem` if needed

**Interfaces:**
- `load_pem_identity` continues to return a `ClientIdentity` and preserves the
  current two password attempts.
- Unsupported traditional PEM ciphers produce a clear user-facing error and a
  documented conversion path to encrypted PKCS#8.

- [x] Add `loads_traditional_encrypted_pem_aes256` for an AES-256-CBC RSA key
  and matching certificate. Assert the private key loads and the certificate
  matches it.
- [x] Add `loads_traditional_encrypted_pem_ec_sec1` for an encrypted EC SEC1
  key and its matching certificate.
- [x] Add `loads_traditional_encrypted_pem_for_supported_ciphers` for
  AES-128/192-CBC, DES-CBC, DES-EDE-CBC, and DES-EDE3-CBC. Use fixed fixtures
  if test-time OpenSSL lacks a cipher on either CI platform.
- [x] Add `retries_traditional_pem_password_once` and
  `rejects_traditional_pem_after_two_wrong_passwords`.
- [x] Add `rejects_malformed_traditional_pem_dek_info` and
  `reports_unsupported_traditional_pem_cipher_without_prompting`.
- [x] Run the focused PEM tests and confirm the legacy-key and error cases fail
  against the current implementation.
- [x] Add the audited pure-Rust PEM, MD5, AES, DES, CBC, and zeroize
  dependencies.
- [x] Parse the traditional PEM label and headers. Derive the decryption key
  with EVP_BytesToKey-compatible MD5 and one iteration, using the first eight
  IV bytes as the salt and the full header IV for CBC decryption.
- [x] Decrypt supported AES and DES-family ciphers and return RSA PKCS#1 or EC
  SEC1 key DER for rustls. Validate all input lengths and cipher names through
  fallible operations. Use `Zeroizing` for temporary cipher keys and decrypted
  buffers, minimizing copies before transferring DER to `PrivateKeyDer`.
- [x] Preserve two password attempts. Add a typed unsupported-cipher error
  and surface it without asking for a password. Keep other key-load failures
  on the existing generic error path.
- [x] Document how to convert an unsupported traditional encrypted PEM key
  to encrypted PKCS#8 in `README.md`.
- [x] Run the focused PEM tests and `cargo test --lib`.

### Task 5: Verify the completed migration and record results

**Files:**
- Verify: all files above
- Modify: `.superpowers/sdd/2026-12-03-pure-rust-crypto/progress.md`
- Modify: `.superpowers/sdd/2026-12-03-pure-rust-crypto/task-2-brief.md`

**Interfaces:**
- The progress record includes the review fixes, final checks, and any
  environment limits. Do not claim checks that were not run.

- [x] Run `cargo fmt --check`.
- [x] Run `cargo clippy --all-targets --all-features --locked -- -D warnings`.
- [x] Run `cargo doc --no-deps --locked`.
- [x] Run `make test` and `make test-contract` with
  `CADAVER_CONTRACT_DIR=/tmp/cadaver-rs-contract/contract`.
- [x] Run the Rust-only Python helper suites, excluding
  `test_build_profiles.py`, and run `make test-full`.
- [x] Confirm LCOV reports contain source records and
  `cargo tree --edges normal --target all` has no OpenSSL packages.
- [x] Build the native release binary and confirm it has no OpenSSL dynamic
  libraries. Keep the Linux runner at Ubuntu 22.04 and its glibc 2.35 note.
- [x] Parse workflow YAML with an available validator. Record if `actionlint`
  is unavailable.
- [x] Run `git diff --check` and inspect changed paths. Confirm there are no C
  source or `upstream/cadaver` changes.
- [x] Update the progress record and task brief with the test results and review
  evidence. Preserve the Python cache directory.
