# Task 5 report

Status: **incomplete / not accepted**. Commit contains an initial case inventory and captures but the required matrix is not complete and the prescribed end-to-end verification did not pass. No server core was changed.

## Work
- Added 24 cases in `tests/contract/cases.py` covering selected startup flags, aliases, local commands, options, invalid values, and pipe/PTY basics.
- Added `tests/contract/INTERFACE.md` with covered and explicitly pending items.
- Captured partial common fixtures. The existing runner update behavior falls back to common fixtures for a profile with no pre-existing override, causing readline and no-readline baselines to collide when outputs differ.

## RED/GREEN and commands
- Initial unittest discovery inside Debian Bookworm: `docker run --rm -v "$PWD:/work" -w /work cadaver-contract-debian:bookworm bash -lc 'python3 -m unittest discover -s tests/contract -p "test_*.py" -v'` — 21 tests, 20 passed, 1 error: build-profile test called before autogen/configuration.
- Build in container succeeded: `timeout 180s ./autogen.sh` and `timeout 300s python3 tests/contract/build_profiles.py --output-dir /tmp/cadaver-builds` (same container command; readline and no-readline binaries produced).
- First capture exposed actual CLI exit status conventions (help/version/error exits are 255); cases were corrected. PTY EOF timed out; changed EOF case to pipe mode.
- Prescribed combined build/capture/run command was attempted repeatedly inside Bookworm. Latest attempt stops at no-readline comparison: `case version-short failed`, since the shared fallback fixture had readline's `readline 8.2` line and no-readline output does not. Therefore no complete GREEN verification, and unittest discovery following the runner did not execute.
- Fixture review found no workspace paths in the captures inspected. Captures are incomplete and are not approved as final fixture baseline.

## Missing coverage / concerns
Missing-HOME, stable rc/.netrc provisioning, unreadable rc, successful server-backed open/close, complete readline/no-readline separated captures, successful full exact-output run, and required final unittest pass remain. The harness overwrites HOME and has no per-case file provisioning. Case coverage count is 24 registered, but does not satisfy the requested full matrix.

## Commit
Recorded in git as the Task 5 work commit; must be followed by a completion/fix commit before treating Task 5 as done.
