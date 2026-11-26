# Rust build targets implementation plan

> **For agentic workers:** Use the executing-plans skill to complete each task.
> Steps use checkbox syntax for tracking.

**Goal:** Make bare `make` build the Rust application and add a release target.

**Architecture:** Add `build` and `build-release` rules to the root
Makefile. Set `build` as the default goal. Keep contract builds isolated and
explicit. Update the build instructions in README and AGENTS.md.

**Tech Stack:** GNU Make and Cargo.

**Spec:** `docs/superpowers/specs/2026-11-23-make-build-targets-design.md`

## Global Constraints

- Use `cargo build --locked` for the default build.
- Keep Cargo's default features enabled for both build targets.
- Keep existing contract output paths and test target behavior unchanged.
- Do not add tests of the contract matrix or its Make wiring.

## Review Focus

- Bare `make` selects the application build instead of `test`.
- `make build-release` selects Cargo's release profile.
- Both builds keep the default readline feature enabled.
- `CARGO` overrides still apply to the new rules.
- Existing test and contract targets remain available.

---

### Task 1: Add Rust application build targets

**Files:**
- Modify: `Makefile`
- Modify: `README.md`
- Modify: `AGENTS.md`

**Interfaces:**
- `make` and `make build` run `cargo build --locked`.
- `make build-release` runs `cargo build --release --locked`.

- [x] **Step 1: Add the build rules**

  Set `build` as the default goal. Add `build` and `build-release` to the
  phony targets. Use the existing `CARGO` variable and `Cargo.toml`.

- [x] **Step 2: Update build documentation**

  Show the default Make build and release Make build in README and AGENTS.md.
  Keep direct Cargo commands available.

- [x] **Step 3: Verify build selection and existing targets**

  Use Make dry runs to check `make`, `make build-release`, `make test`, and the
  contract targets. Confirm the dry runs select the expected commands.

- [x] **Step 4: Build both application profiles**

  Run `make` and `make build-release`. Confirm Cargo creates
  `target/debug/cadaver-rs` and `target/release/cadaver-rs`.

- [x] **Step 5: Check formatting and repository state**

  Run `git diff --check` and the 80-column check for edited text files. Confirm
  no contract runner tests or test target wiring changed.
