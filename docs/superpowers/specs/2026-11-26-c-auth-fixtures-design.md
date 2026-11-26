# C Authentication Fixture Design

The C contract cases for long credentials currently wait for prompts that C does
not show. The C readers truncate input at 255 characters, while the credential
callback rejects strings only at 256 characters. The tests should follow the
prompts C actually shows and record its output separately from Rust.

Add per-profile C input overrides to the contract case model. The runner uses
these overrides only for the C implementation. Store the affected C outputs
under `tests/contract/fixtures/c/`, leaving shared and Rust fixtures unchanged.
Document the truncation and retry behavior in the original C repository's
`BUGS.md`. Do not modify the C source or its submodule.
