# C Authentication Fixture Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans
> to implement this plan task-by-task. Steps use checkbox syntax for tracking.

**Goal:** Make the C credential-length contract cases finish through C's actual
prompts, while keeping Rust comparisons unchanged and documenting the C bug.

**Architecture:** Add profile-keyed C input overrides to the contract case model
and select them only for C runs. Store only the affected C output under
implementation-specific fixture paths. Add the bug note in the original C
checkout without changing its source.

**Tech Stack:** Python, contract fixtures, Markdown.

**Spec:** `docs/superpowers/specs/2026-11-26-c-auth-fixtures-design.md`

## Global Constraints

- Do not modify `upstream/cadaver` or build inside the C submodule.
- Preserve common and Rust fixtures.
- Do not normalize away behavior differences. Normalize only the dynamic
  contract root path in terminal captures.
- Do not push without an explicit request.

## Review Focus

- C readline password retry uses the C-specific follow-up input.
- C no-readline username truncation and password prompts complete.
- Rust input selection and fixtures remain unchanged.
- Contract-root paths do not depend on the checkout location.

## Tasks

### Task 1: Select C-specific input sequences

**Files:** `tests/contract/cases.py`, `tests/contract/run.py`,
`tests/contract/test_contract.py`

- [x] Add a failing test for per-profile C input selection and Rust fallback.
- [x] Add the profile-keyed C input field and use it only for C runs.
- [x] Run the focused test and the Python contract helper suite.

### Task 2: Record C outputs and document the behavior

**Files:** `tests/contract/fixtures/c/`,
`/Users/jeduardo/src/github.com/notroj/cadaver/BUGS.md`

- [x] Capture C readline and no-readline outputs in C-specific fixtures.
- [x] Keep `--update-fixtures` writing existing C-specific overrides.
- [x] Document the input truncation and retry prompts in `BUGS.md`.
- [x] Verify the C source submodule remains unchanged.

### Task 3: Verify both implementations

- [x] Run the C contract profiles and confirm all cases finish.
- [x] Run the Rust contract profiles and focused credential cases.
- [x] Normalize dynamic contract-root paths without editing fixtures.
- [x] Run `git diff --check` in both repositories.
