# Issue #2 Secret Handling Implementation Plan

> **For agentic workers:** Use superpowers:executing-plans to implement this
> plan task by task. Steps use checkbox syntax for tracking.

**Goal:** Resolve all credential and private-key memory findings recorded in
cadaver-rs issue #2.

**Architecture:** Use `zeroize::Zeroizing` for application-owned secrets. Add
a private `SecretString` wrapper that redacts its value from `Debug`. Remove
the Unix password prompt's extra plaintext copy. Keep dependency-owned memory
outside the zeroization guarantee.

**Tech Stack:** Rust 2024, `zeroize`, reqwest, Rustls, existing unit tests.

**Spec:** `docs/superpowers/specs/2026-12-05-issue-2-secret-handling.md`

## Global Constraints

- Add no dependencies.
- Preserve public APIs and existing authentication and TLS behavior.
- Do not change C source or `upstream/cadaver`.
- Limit zeroization claims to buffers owned by cadaver-rs.
- Write failing tests before changes to observable behavior. For memory
  wiping, test preserved behavior and rely on `Zeroizing` drop behavior. Do not
  inspect freed memory with unsafe test code.

## Review Focus

- Exercise wrong, successful, and aborted certificate-password attempts for
  PKCS#12, encrypted PKCS#8, and traditional PEM in the Task 2 tests.
- Password length rejection and HTTP retry remain covered by the
  `auth-password-too-long` and `auth-retry` contract cases.
- `.netrc` host matching and comments remain covered by
  `netrc_credentials_selects_matching_machine`.
- Basic auth sends the same header after storage changes. Cover it with
  `basic_auth_request_sends_expected_header`.
- Plain PEM and the three encrypted formats retain key and chain behavior.
  Cover them with identity loading tests in Task 2.

---

### Task 1: Protect HTTP credentials and redact Debug output

**Files:**
- Modify: `src/session.rs`
- Test: `src/session.rs` unit tests

**Interfaces:**
- Keep `CredentialPrompter` and `DavSession` public interfaces unchanged.
- Add private `SecretString(Zeroizing<String>)` with `new(String) -> Self`
  and `as_str(&self) -> &str`. Derive `Clone` and `Default`, and redact its
  value from `Debug`.
- Store `Credentials.username` and `.password` as `SecretString`.
- Add `parse_netrc_credentials(contents: &str, host: &str) ->
  Option<Credentials>`.

- [ ] **Step 1: Add the failing Debug regression test**

Add `credentials_debug_redacts_values`. Format credentials containing distinct
username and password sentinels. Assert neither value appears in the output.

- [ ] **Step 2: Run the test and confirm it fails**

Run: `cargo test credentials_debug_redacts_values`
Expected: FAIL because derived `Debug` prints credential values.

- [ ] **Step 3: Add zeroizing credential storage and redacted Debug**

Implement `SecretString` with `Zeroizing<String>` storage and a redacted
`Debug` implementation. Update the regression test to construct wrapped
fields and implement `parse_netrc_credentials`. Keep zeroizing clones for
request workers. Pass `SecretString::as_str()` to reqwest where its API permits.

- [ ] **Step 4: Add and run authentication and netrc behavior tests**

Add `netrc_credentials_selects_matching_machine`. Check host matching,
comments, and returned values. Add
`basic_auth_request_sends_expected_header`, using a local HTTP server and the
literal expected header `Basic dXNlcjpwYXNz`.

Run: `cargo test netrc_credentials_selects_matching_machine`
Expected: PASS.

Run: `cargo test basic_auth_request_sends_expected_header`
Expected: PASS.

- [ ] **Step 5: Zeroize `.netrc` input and prompted credentials**

Wrap `.netrc` file contents in `Zeroizing<String>` before parsing. Wrap
prompted HTTP passwords before validation so rejection and error returns also
clear them. Preserve the existing prompt trait.

- [ ] **Step 6: Run focused and contract tests**

Run: `cargo test session::tests`
Expected: PASS, including new credential tests and existing session tests.

Run:
```sh
contract_dir=$(mktemp -d /tmp/cadaver-rs-issue2-contract.XXXXXX)
contract_parent=$(mktemp -d /tmp/c-XXXXXXXXXX)
contract_alias="$contract_parent/ct"
ln -s "$PWD/tests/contract" "$contract_alias"
export RUST_TARGET_DIR="$PWD/target/ci"
export CONTRACT_OUTPUT_DIR="$contract_dir"
export CADAVER_CONTRACT_DIR="$contract_alias"
make test-contract
```
Expected for the affected cases: PASS for auth retry and password length.
The full local macOS matrix may still report existing terminal path-wrap
mismatches. Record those without changing fixtures.

---

### Task 2: Protect certificate passwords and private-key buffers

**Files:**
- Modify: `src/session.rs`
- Modify: `src/terminal.rs`
- Test: `src/session.rs` and `src/terminal.rs` unit tests

**Interfaces:**
- Keep `CredentialPrompter::prompt_password` returning `Option<String>`.
- Change private `ClientIdentity.private_key` to
  `Zeroizing<PrivateKeyDer<'static>>`.
- Store `Pkcs12Bags.private_keys` as wrapped private-key DER values.

- [x] **Step 1: Pin plain-input behavior and certificate loading**

Extend `plain_input_replaces_invalid_utf8_sequences` to cover CRLF trimming.
Add `loads_unencrypted_pem_identity` using a matching test certificate and
key. Add `retries_encrypted_pkcs8_password_once`,
`aborts_encrypted_pkcs12_prompt`, `aborts_encrypted_pkcs8_prompt`, and
`aborts_traditional_pem_prompt`. Run these tests and the plain-input test
before changing buffer handling.

Run: `cargo test loads_unencrypted_pem_identity`
Expected: PASS.

Run: `cargo test retries_encrypted_pkcs8_password_once`
Expected: PASS.

Run: `cargo test aborts_`
Expected: PASS for all three certificate formats.

- [x] **Step 2: Remove the Unix prompt's extra plaintext copy**

Read the password once with terminal echo disabled. Keep raw input bytes in
`Zeroizing<Vec<u8>>` in `read_plain_input` and `spawn_plain_input`. Decode them
into the returned `String`, and remove the Unix format-and-reread path.
Preserve prompt, EOF, signal, and line-ending behavior.

- [x] **Step 3: Wrap prompted certificate passwords**

Wrap each returned password in `SecretString` before calling the PKCS#12,
encrypted PKCS#8, or traditional PEM decoder. Use `as_str().as_bytes()` at
the decoder boundary. Keep current retry counts and messages.

- [x] **Step 4: Wrap application-owned private-key bytes**

Wrap certificate-file contents, parsed private-key DER, PKCS#12 key
candidates, and decrypted PEM key bytes in `Zeroizing`. Move decoded PKCS#12
`PrivateKeyInfo` key bytes into `Zeroizing` after encoding them. Move plaintext
private-key contents from parsed PEM blocks into wrapped DER values. Clone
wrapped keys only for transfer to Rustls or its key provider. The wrapped
`ClientIdentity` key must drop after Rustls receives its clone.

- [x] **Step 5: Run certificate-loading regression tests**

Run: `cargo test retries_an_encrypted_pkcs12_password_once`
Expected: PASS.

Run: `cargo test retries_traditional_pem_password_once`
Expected: PASS.

Run: `cargo test retries_encrypted_pkcs8_password_once`
Expected: PASS.

Run: `cargo test encodes_pkcs12_private_key_into_zeroizing_der`
Expected: PASS.

Run: `cargo test encrypted_pem_fixture`
Expected: PASS.

Run: `cargo test aborts_`
Expected: PASS for all three certificate formats.

Run: `cargo test loads_unencrypted_pem_identity`
Expected: PASS.

Run: `cargo test session::tests`
Expected: PASS, including aborted and wrong-password cases.

---

### Task 3: Verify, commit, and open the PR

**Files:**
- Modify: `docs/superpowers/specs/2026-12-05-issue-2-secret-handling.md`
- Modify: `docs/superpowers/plans/2026-12-05-issue-2-secret-handling.md`
- Review: all changed Rust files

**Interfaces:**
- Base branch: `main`.
- PR title starts with `fix(security):` and references issue #2.

- [x] **Step 1: Run full Rust verification**

Run: `cargo fmt --all -- --check`
Expected: PASS.

Run: `cargo clippy --all-targets --all-features -- -D warnings`
Expected: PASS.

Run: `make test`
Expected: PASS for readline and no-readline profiles.

Run:
```sh
contract_dir=$(mktemp -d /tmp/cadaver-rs-issue2-contract.XXXXXX)
contract_parent=$(mktemp -d /tmp/c-XXXXXXXXXX)
contract_alias="$contract_parent/ct"
ln -s "$PWD/tests/contract" "$contract_alias"
export RUST_TARGET_DIR="$PWD/target/ci"
export CONTRACT_OUTPUT_DIR="$contract_dir"
export CADAVER_CONTRACT_DIR="$contract_alias"
make test-contract
```
Expected: The no-readline contract matrix passes. The local macOS readline
matrix may report the known path-wrap mismatches in `content-commands` and
`client-cert-encrypted`. Record these without changing fixtures. Required PR CI
must pass before merging.

Run: `cargo doc --no-deps`
Expected: PASS.

- [x] **Step 2: Inspect the diff and repository state**

Run: `git diff --check` and inspect `git diff`.
Expected: only issue #2 implementation, tests, and its design/plan are changed.

- [x] **Step 3: Commit and create the PR**

Commit with `fix(security): zeroize credential and key buffers`. Push only the
feature branch, then open a PR against `main` with `Fixes #2` in the body.

- [ ] **Step 4: Wait for CI, merge, and cut the release**

Wait for required PR checks. If all pass, merge the PR. Wait for the resulting
release-please PR, inspect its version and notes, and merge it. Wait for the
release workflow, then verify the tag, assets, and checksums.
