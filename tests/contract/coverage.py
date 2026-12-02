#!/usr/bin/env python3
"""Merge Rust coverage profiles and create LLVM reports."""
import argparse
import re
from pathlib import Path
import subprocess
import sys


ROOT = Path(__file__).resolve().parents[2]


def raw_profiles(profile_dirs):
    return sorted({
        profile.resolve()
        for profile_dir in profile_dirs
        for profile in profile_dir.rglob("*.profraw")
        if profile.is_file()
    })


def merge_profiles(args):
    profiles = raw_profiles(args.profile_dir)
    if not profiles:
        print("no .profraw files found in the profile directories",
              file=sys.stderr)
        return 2

    args.output_dir.mkdir(parents=True, exist_ok=True)
    input_list = args.output_dir / "profiles.txt"
    input_list.write_text("".join(str(profile) + "\n" for profile in profiles))
    merged_profile = args.output_dir / "merged.profdata"
    summary_path = args.output_dir / "summary.txt"
    html_dir = args.output_dir / "html"
    source_regex = "^%s/.*\\.rs$" % re.escape(str(ROOT / "src"))

    commands = [
        [
            str(args.llvm_profdata),
            "merge",
            "--sparse",
            "--input-files=" + str(input_list),
            "--output=" + str(merged_profile),
        ],
        [
            str(args.llvm_cov),
            "report",
            str(args.binary),
            "--instr-profile=" + str(merged_profile),
            "--include-filename-regex=" + source_regex,
        ],
    ]
    try:
        subprocess.run(commands[0], check=True, capture_output=True, text=True)
        report = subprocess.run(
            commands[1], check=True, capture_output=True, text=True
        )
        lcov_path = args.output_dir / "lcov.info"
        if lcov_path.exists():
            lcov_path.unlink()
        lcov_report = subprocess.run(
            [
                str(args.llvm_cov),
                "export",
                "--format=lcov",
                str(args.binary),
                "--instr-profile=" + str(merged_profile),
                "--include-filename-regex=" + source_regex,
            ],
            check=True,
            capture_output=True,
            text=True,
        )
        lcov_path.write_text(lcov_report.stdout)
        summary_path.write_text(report.stdout)
        html_dir.mkdir(parents=True, exist_ok=True)
        subprocess.run(
            [
                str(args.llvm_cov),
                "show",
                str(args.binary),
                "--instr-profile=" + str(merged_profile),
                "--format=html",
                "--output-dir=" + str(html_dir),
                "--include-filename-regex=" + source_regex,
            ],
            check=True,
            capture_output=True,
            text=True,
        )
    except subprocess.CalledProcessError as error:
        detail = error.stderr.strip() or error.stdout.strip()
        print(
            "coverage command failed with exit %d: %s" % (
                error.returncode, detail or error.cmd,
            ),
            file=sys.stderr,
        )
        return error.returncode if error.returncode > 0 else 1
    except OSError as error:
        print("could not run coverage tool: %s" % error, file=sys.stderr)
        return 1

    print("coverage reports written to %s" % args.output_dir)
    return 0


def main(argv=None):
    parser = argparse.ArgumentParser()
    commands = parser.add_subparsers(dest="command", required=True)
    merge = commands.add_parser("merge")
    merge.add_argument("--profile-dir", action="append", required=True,
                       type=Path)
    merge.add_argument("--binary", required=True, type=Path)
    merge.add_argument("--llvm-profdata", required=True, type=Path)
    merge.add_argument("--llvm-cov", required=True, type=Path)
    merge.add_argument("--output-dir", required=True, type=Path)
    args = parser.parse_args(argv)

    if args.command == "merge":
        return merge_profiles(args)
    parser.error("unsupported command: %s" % args.command)


if __name__ == "__main__":
    raise SystemExit(main())
