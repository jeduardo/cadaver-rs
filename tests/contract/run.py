#!/usr/bin/env python3
"""Execute black-box CLI contract cases against a supplied binary."""
import argparse
from collections import Counter
import os
import re
from pathlib import Path
import shutil
import sys

from cases import CASES
from harness import run_program
from webdav_server import WebDAVServer

WORKSPACE = Path("/tmp/cadaver-contract")
FIXTURES = Path(__file__).with_name("fixtures")


def fixture_directory(root, profile, case_id):
    override = Path(root) / profile / case_id
    return override if override.is_dir() else Path(root) / "common" / case_id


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


def compare_result(case, result, fixture_dir, update_fixtures=False,
                   fixture_root=None, profile="readline"):
    if result.timed_out:
        raise AssertionError("case %s failed: process timed out" % case.id)
    if result.exit_code != case.expected_status:
        raise AssertionError("case %s failed: status: expected %s, got %s" %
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
            update_fixture_for_profile(fixture_root, profile, case.id, actual)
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
        raise AssertionError("case %s failed: %s" % (case.id, "; ".join(errors)))


def run_case(binary, case, fixture_root=FIXTURES, profile="readline",
             update_fixtures=False):
    workspace = WORKSPACE
    workspace.mkdir(parents=True, exist_ok=False)
    created_workspace = True
    server = None
    fixture_root = Path(case.fixture_dir).parent.parent
    fixture = fixture_directory(fixture_root, profile, case.id)
    try:
        server = WebDAVServer()
        server.start()
        home = workspace / "home"
        arguments = tuple(
            str(home / "test.rc") if arg == "$HOME/test.rc"
            else str(home) if arg == "$HOME"
            else arg
            for arg in case.arguments
        )
        environment = {
            "LC_ALL": "C.UTF-8",
            "LANG": "C.UTF-8",
            "TERM": "xterm",
            **dict(case.environment),
        }
        setup = (lambda home, work: case.setup(home, work, server)) if case.setup else None
        result = run_program(
            Path(binary), arguments, case.input_bytes, workspace, environment,
            case.use_pty, case.timeout_seconds, setup=setup,
            wait_for=case.wait_for,
        )
        compare_result(case, result, fixture, update_fixtures, fixture_root, profile)
        for check in case.outcome_checks:
            check(server, workspace / "work")
    finally:
        if server is not None:
            server.close()
        if created_workspace:
            shutil.rmtree(workspace, ignore_errors=True)


def main(argv=None):
    parser = argparse.ArgumentParser()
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
    try:
        for case in selected:
            run_case(binary, case, FIXTURES, args.profile, args.update_fixtures)
    except Exception as error:
        print(str(error), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
