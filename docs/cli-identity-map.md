# CLI identity map

The Rust client has a separate command name and display identity. C output and
shared compatibility names remain unchanged.

## Rust identity

- Executable and crate: `cadaver-rs` and `cadaver_rs`. Covered by
  `tests/rust_cli.rs::executable_uses_the_rust_binary_name`.
- Help and option hints: use `cadaver-rs`. Covered by
  `help_identifies_the_rust_client` and
  `invalid_option_uses_the_rust_identity_in_diagnostics`.
- Help link: use `github.com/jeduardo/cadaver-rs`. Covered by
  `help_identifies_the_rust_client`.
- `help about` description: use `cadaver-rs`. Covered by
  `about_help_uses_the_rust_identity`.
- Version: show `cadaver-rs` followed by the Cargo package version. Omit Neon
  and GNU Readline versions because they describe the C build. Covered by
  `version_uses_rust_identity_without_c_library_versions`. The C client and
  its contract fixtures continue to report `0.28`.
- Error prefix: use `cadaver-rs:`. Covered by
  `invalid_option_uses_the_rust_identity_in_diagnostics`.
- Edit temporary file prefix: use `cadaver-rs-edit-`. Covered by
  `local::tests::edit_temporary_file_uses_rust_identity`.

## Compatibility names

Keep `.cadaverrc`, `.cadaver-locks`, and the WebDAV namespace
`http://webdav.org/cadaver/custom-properties/` unchanged. Tests in
`tests/config.rs` and `tests/rust_cli.rs` cover these names.

The C binary, its output, and its contract fixtures keep the upstream C
identity.
