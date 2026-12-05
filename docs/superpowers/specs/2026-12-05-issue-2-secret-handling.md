# Issue #2 Secret Handling Design

## Intent

Fix every Rust finding currently recorded in cadaver-rs issue #2. Reduce the
amount of time application-owned passwords and private-key bytes remain in
ordinary heap buffers, and prevent Debug output from revealing credentials.

## Scope

- Zeroize prompted PKCS#12, encrypted PKCS#8, and traditional PEM passwords.
- Avoid temporary plaintext copies in the Unix terminal password prompt.
- Store cached HTTP credentials in zeroizing values, including clones.
- Zeroize `.netrc` contents and owned parsed credentials.
- Redact credential values from `Credentials` Debug output.
- Zeroize cadaver-rs-owned private-key file and DER buffers after use or
  transfer to the TLS provider.
- Preserve authentication, certificate loading, retry, and command behavior.

## Out of scope

- Changing the public `CredentialPrompter` password return type.
- Claiming to erase memory owned internally by reqwest, Rustls, OpenSSL, or
  other dependencies after those values cross their APIs.
- Adding a new dependency or changing C code.

## Approaches

1. Fix only certificate decryption passwords. This leaves the broader findings
   already attached to issue #2 unresolved.
2. Fix all issue #2 findings with the existing `zeroize` dependency. This is the
   selected approach because the request is to resolve issue #2 as it stands.

## Design

Use `Zeroizing` for owned password strings, `.netrc` input, private-key DER,
private-key file contents, and decrypted private-key buffers. For PKCS#12,
move decoded `PrivateKeyInfo` key bytes into `Zeroizing` after encoding and
before dropping the returned object. Keep wrappers until the data is cleared or
transferred to a crypto dependency.
Replace the Unix password prompt's format-and-reread path with a single hidden
input read. Provide a custom `Debug` implementation for credentials that
redacts both values. Keep wire requests and TLS behavior unchanged.

## Tests

Add regression tests for redacted Debug output, matching `.netrc` lookup, and
the Basic authorization header. Retain and run the PKCS#12, encrypted PKCS#8,
and traditional PEM success and retry tests. Memory after deallocation will
not be inspected with unsafe test code. The implementation will rely on the
existing `zeroize::Zeroizing` drop behavior.
