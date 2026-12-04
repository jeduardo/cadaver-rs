#!/usr/bin/env python3
"""Run Rust tests and merge their coverage profiles."""
import argparse
from pathlib import Path
import subprocess
import sys


ROOT = Path(__file__).resolve().parents[2]
COVERAGE_HELPER = Path(__file__).with_name("coverage.py")


def run_make(target):
    command = ["make", "--no-print-directory", "COVERAGE=1", target]
    try:
        result = subprocess.run(command, cwd=ROOT, check=False)
    except OSError as error:
        print("could not run make target %s: %s" % (target, error),
              file=sys.stderr)
        return 127
    print("make %s: exit=%d" % (target, result.returncode))
    return result.returncode


def run_merge(args, profile):
    unit_dir = args.rust_target_dir / "coverage" / "unit" / profile
    raw_dir = args.coverage_dir / "contract" / profile / "raw"
    target_dir = args.rust_target_dir / "coverage" / "contract" / profile
    output_dir = args.coverage_dir / "merged" / profile
    command = [
        sys.executable,
        str(COVERAGE_HELPER),
        "merge",
        "--profile-dir",
        str(unit_dir),
        "--profile-dir",
        str(raw_dir),
        "--binary",
        str(target_dir / "debug" / "cadaver-rs"),
        "--llvm-profdata",
        args.llvm_profdata,
        "--llvm-cov",
        args.llvm_cov,
        "--output-dir",
        str(output_dir),
    ]
    try:
        result = subprocess.run(command, cwd=ROOT, check=False)
    except OSError as error:
        print("could not merge %s coverage: %s" % (profile, error),
              file=sys.stderr)
        return 127
    print("coverage merge %s: exit=%d" % (profile, result.returncode))
    return result.returncode


def main(argv=None):
    parser = argparse.ArgumentParser()
    parser.add_argument("--coverage-dir", required=True, type=Path)
    parser.add_argument("--rust-target-dir", required=True, type=Path)
    parser.add_argument("--llvm-profdata", required=True)
    parser.add_argument("--llvm-cov", required=True)
    args = parser.parse_args(argv)

    results = [run_make("test"), run_make("test-contract")]
    results.extend(run_merge(args, profile) for profile in (
        "readline", "no-readline",
    ))
    return 1 if any(result != 0 for result in results) else 0


if __name__ == "__main__":
    raise SystemExit(main())
