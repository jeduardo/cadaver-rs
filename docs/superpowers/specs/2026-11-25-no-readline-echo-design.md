# macOS no-readline PTY fixtures

## Context

The shared no-readline auth fixtures record Linux terminal output. On macOS,
the C no-readline client emits `^D\b\b` for Ctrl-D at the shell prompt. Rust
emitted the same bytes before a proposed termios change. Clearing `ECHOCTL`
changed Rust's output to a raw control byte and moved it away from C.

The C no-readline overlong-credential cases also differ from Rust. For the
overlong username, the fallback reads at most 255 bytes and then asks for a
password. For the overlong password, C asks for another username. Both cases
wait for input that the Rust cases do not request. These are real C behavior
differences and must remain visible.

## Decision

Keep application terminal handling unchanged. Store C and Rust macOS output separately for the auth cases. The abort cases
complete in both clients, but their final Ctrl-D echo appears on opposite sides
of the prompt's line ending. The overlong-credential cases also differ because
C waits for more credentials. Do not normalize control characters or overwrite
Linux fixtures.

Fixture lookup order:

1. `fixtures/rust/platform/macos/<profile>/<case>` on macOS.
2. `fixtures/rust/<profile>/<case>` for Rust-specific output.
3. `fixtures/platform/macos/<profile>/<case>` on macOS.
4. `fixtures/<profile>/<case>`.
5. `fixtures/common/<case>`.

C fixture updates on macOS write a platform fixture only when output differs
from the existing profile or common fixture. Rust platform fixtures require an
explicit `--update-platform-fixtures` run. Capture C output first where the C
case completes. Keep C timeouts and other mismatches visible.

## Goals

- Preserve exact platform output and keep C/Rust differences visible.
- Keep Linux fixtures unchanged.
- Preserve Rust-specific fixtures and Rust identity output.
- Use a portable editor executable path in contract cases.

## Non-goals

- Change terminal modes in the application.
- Normalize Ctrl-D output or backspaces.
- Normalize Rustyline redraw output.
- Modify the original C checkout or its submodule.
