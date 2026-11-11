#!/usr/bin/env python3
"""Entry point for contract cases; case inventory is supplied by contract suite."""
import argparse
import os
from pathlib import Path
import shutil
import sys

WORKSPACE = Path("/tmp/cadaver-contract")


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
    try:
        WORKSPACE.mkdir()
    except FileExistsError:
        print("workspace already exists: %s" % WORKSPACE, file=sys.stderr)
        return 2
    try:
        (WORKSPACE / "home").mkdir()
        (WORKSPACE / "work").mkdir()
        print("no contract cases are registered", file=sys.stderr)
        return 2
    finally:
        shutil.rmtree(WORKSPACE)


if __name__ == "__main__":
    raise SystemExit(main())
