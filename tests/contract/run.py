#!/usr/bin/env python3
"""Execute black-box CLI contract cases against a supplied binary."""
import argparse
from collections import Counter
from dataclasses import dataclass
import os
import re
from pathlib import Path
import shutil
import sys

from cases import CASES
from harness import run_program
from webdav_server import WebDAVServer

WORKSPACE = Path("/tmp/cadaver-contract")
CONTRACT_DIR = Path(__file__).resolve().parent
FIXTURES = CONTRACT_DIR / "fixtures"
FIXTURE_SERVER_URL = b"http://127.0.0.1:18080/"
CONTRACT_PATH_PREFIX = b"/work/tests/contract"
PTY_PROMPT_PATTERN = rb"dav:[^\r\n]*> "


@dataclass(frozen=True)
class CaseOutcome:
    case_id: str
    status: str
    detail: str = ""


class CaseFailure(AssertionError):
    def __init__(self, message, timed_out=False):
        super().__init__(message)
        self.timed_out = timed_out


def fixture_directory(root, profile, case_id, implementation="c"):
    root = Path(root)
    if implementation not in ("c", "rust"):
        raise ValueError("invalid implementation: %s" % implementation)
    override = root / implementation / profile / case_id
    if override.is_dir():
        return override
    profile_override = root / profile / case_id
    if profile_override.is_dir():
        return profile_override
    return root / "common" / case_id


def update_fixture_for_profile(root, profile, case_id, actual):
    common = Path(root) / "common" / case_id
    destination = common
    if common.is_dir():
        existing = {p.name: p.read_bytes() for p in common.iterdir() if p.is_file()}
        if existing != actual:
            destination = Path(root) / profile / case_id
    destination.mkdir(parents=True, exist_ok=True)
    if destination == common:
        shutil.rmtree(Path(root) / profile / case_id, ignore_errors=True)
    for name, value in actual.items():
        (destination / name).write_bytes(value)
    return destination


def update_fixture_for_target(root, implementation, profile, case_id, actual):
    if implementation == "c":
        return update_fixture_for_profile(root, profile, case_id, actual)
    if implementation != "rust":
        raise ValueError("invalid implementation: %s" % implementation)

    shared = fixture_directory(root, profile, case_id, implementation="c")
    existing = (
        {p.name: p.read_bytes() for p in shared.iterdir() if p.is_file()}
        if shared.is_dir() else {}
    )
    destination = Path(root) / "rust" / profile / case_id
    if existing == actual:
        shutil.rmtree(destination, ignore_errors=True)
        return shared

    shutil.rmtree(destination, ignore_errors=True)
    destination.mkdir(parents=True, exist_ok=True)
    for name, value in actual.items():
        (destination / name).write_bytes(value)
    return destination


def compare_result(case, result, fixture_dir, update_fixtures=False,
                   fixture_root=None, profile="readline", implementation="c"):
    if result.timed_out:
        raise CaseFailure(
            "case %s failed: process timed out" % case.id, timed_out=True
        )
    if result.exit_code != case.expected_status:
        raise CaseFailure("case %s failed: status: expected %s, got %s" %
                          (case.id, case.expected_status, result.exit_code))
    actual = {"status.txt": (str(result.exit_code) + "\n").encode()}
    if case.use_pty:
        terminal = result.terminal
        for pattern, replacement in case.terminal_normalizations:
            terminal = re.sub(pattern, replacement, terminal)
        actual["terminal.txt"] = terminal
    else:
        actual.update({"stdout.txt": result.stdout, "stderr.txt": result.stderr})
    fixture_dir = Path(fixture_dir)
    if update_fixtures:
        if fixture_root is not None:
            update_fixture_for_target(
                fixture_root, implementation, profile, case.id, actual
            )
        else:
            fixture_dir.mkdir(parents=True, exist_ok=True)
            for name, value in actual.items():
                (fixture_dir / name).write_bytes(value)
        return
    errors = []
    for name, value in actual.items():
        fixture = fixture_dir / name
        if not fixture.is_file():
            errors.append(f"missing fixture {fixture}")
            continue
        expected = fixture.read_bytes()
        if name == "terminal.txt" and case.id == "remote-glob-interrupt":
            # C's GLOB_NOSORT order is unstable, so compare result names only.
            pattern = rb"\b(?:item-[0-9]{4}\.txt|readme\.txt)\b"
            expected_matches = Counter(re.findall(pattern, expected))
            actual_matches = Counter(re.findall(pattern, value))
            if expected_matches != actual_matches:
                errors.append("terminal.txt: glob match contents differ")
            expected = re.sub(pattern, b"", expected)
            value = re.sub(pattern, b"", value)
        if expected != value:
            errors.append(f"{name}: expected {expected!r}, got {value!r}")
    if errors:
        raise CaseFailure("case %s failed: %s" % (case.id, "; ".join(errors)))


def run_case(binary, case, fixture_root=None, profile="readline",
             update_fixtures=False, implementation="c"):
    workspace = WORKSPACE
    workspace.mkdir(parents=True, exist_ok=False)
    created_workspace = True
    server = None
    fixture_root = (
        Path(fixture_root) if fixture_root is not None
        else Path(case.fixture_dir).parent.parent
    )
    fixture = fixture_directory(
        fixture_root, profile, case.id, implementation
    )
    try:
        server = WebDAVServer()
        server.start()
        home = workspace / "home"
        arguments = tuple(
            str(home / "test.rc") if arg == "$HOME/test.rc"
            else str(home) if arg == "$HOME"
            else arg.replace(FIXTURE_SERVER_URL.decode(), server.url)
                 .replace(CONTRACT_PATH_PREFIX.decode(), str(CONTRACT_DIR))
            for arg in case.arguments
        )
        input_bytes = case.input_bytes.replace(
            FIXTURE_SERVER_URL, server.url.encode()
        ).replace(CONTRACT_PATH_PREFIX, os.fsencode(CONTRACT_DIR))
        environment = {
            "LC_ALL": "C.UTF-8",
            "LANG": "C.UTF-8",
            "TERM": "xterm",
            **{
                key: (
                    value.replace(
                        CONTRACT_PATH_PREFIX.decode(), str(CONTRACT_DIR)
                    )
                    if isinstance(value, str) else value
                )
                for key, value in case.environment.items()
            },
        }
        setup = (lambda home, work: case.setup(home, work, server)) if case.setup else None
        result = run_program(
            Path(binary), arguments, input_bytes, workspace, environment,
            case.use_pty, case.timeout_seconds, setup=setup,
            wait_for=case.wait_for,
            input_prompt_pattern=(
                PTY_PROMPT_PATTERN if case.use_pty else None
            ),
            wait_for_raw_mode=(
                case.use_pty and implementation == "c"
                and profile == "readline"
            ),
        )
        server_url = server.url.encode()
        if server_url != FIXTURE_SERVER_URL:
            for stream in ("stdout", "stderr", "terminal"):
                output = getattr(result, stream)
                setattr(
                    result, stream,
                    output.replace(server_url, FIXTURE_SERVER_URL).replace(
                        os.fsencode(CONTRACT_DIR), CONTRACT_PATH_PREFIX
                    ),
                )
        compare_result(
            case, result, fixture, update_fixtures, fixture_root, profile,
            implementation,
        )
        for check in case.outcome_checks:
            check(server, workspace / "work")
    finally:
        if server is not None:
            server.close()
        if created_workspace:
            shutil.rmtree(workspace, ignore_errors=True)


def run_cases(binary, cases, fixture_root, profile, implementation,
              update_fixtures=False):
    outcomes = []
    for case in cases:
        try:
            run_case(
                binary, case, fixture_root, profile, update_fixtures,
                implementation,
            )
        except Exception as error:
            status = "TIMEOUT" if getattr(error, "timed_out", False) else "FAIL"
            outcomes.append(CaseOutcome(case.id, status, str(error)))
        else:
            outcomes.append(CaseOutcome(case.id, "PASS"))
    return outcomes


def main(argv=None):
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "--implementation", required=True, choices=("c", "rust")
    )
    parser.add_argument("--binary", required=True)
    parser.add_argument("--profile", required=True)
    parser.add_argument("--case")
    parser.add_argument("--update-fixtures", action="store_true")
    args = parser.parse_args(argv)
    binary = Path(args.binary)
    if not binary.is_file() or not os.access(binary, os.X_OK):
        print("invalid binary: %s" % binary, file=sys.stderr)
        return 2
    if args.profile not in ("readline", "no-readline"):
        print("invalid profile: %s" % args.profile, file=sys.stderr)
        return 2
    selected = [case for case in CASES if args.case is None or case.id == args.case]
    if args.case and not selected:
        print("unknown case: %s" % args.case, file=sys.stderr)
        return 2
    if not selected:
        print("no contract cases are registered", file=sys.stderr)
        return 2
    outcomes = run_cases(
        binary, selected, FIXTURES, args.profile, args.implementation,
        args.update_fixtures,
    )
    for outcome in outcomes:
        detail = outcome.detail.replace("\n", " ")
        if len(detail) > 500:
            detail = detail[:497] + "..."
        suffix = ": " + detail if detail else ""
        print(
            "%s %s/%s/%s%s" % (
                outcome.status, args.implementation, args.profile,
                outcome.case_id, suffix,
            )
        )
    counts = Counter(outcome.status for outcome in outcomes)
    print(
        "SUMMARY %s/%s: pass=%d fail=%d timeout=%d" % (
            args.implementation, args.profile, counts["PASS"],
            counts["FAIL"], counts["TIMEOUT"],
        )
    )
    return 1 if counts["FAIL"] or counts["TIMEOUT"] else 0


if __name__ == "__main__":
    raise SystemExit(main())
