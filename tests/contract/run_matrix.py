#!/usr/bin/env python3
"""Run contract tests against supplied client binaries."""
import argparse
from dataclasses import dataclass
import os
from pathlib import Path
from queue import Empty, Queue
import re
import subprocess
import sys
from threading import Thread
import time

from process_utils import terminate_process_group

ROOT = Path(__file__).resolve().parents[2]
CONTRACT_RUNNER = Path(__file__).with_name("run.py")
PROFILES = ("readline", "no-readline")
MATRIX_TARGET_TIMEOUT_SECONDS = 1800


@dataclass(frozen=True)
class TargetResult:
    implementation: str
    profile: str
    passed: int
    failed: int
    timed_out: int
    exit_code: int


def run_target(implementation, profile, binary, output_dir,
               timeout_seconds=MATRIX_TARGET_TIMEOUT_SECONDS):
    logs_dir = output_dir / "logs"
    logs_dir.mkdir(parents=True, exist_ok=True)
    log_path = logs_dir / (implementation + "-" + profile + ".log")
    command = [
        sys.executable, "-u", str(CONTRACT_RUNNER),
        "--implementation", implementation,
        "--binary", str(binary),
        "--profile", profile,
    ]
    print("RUN %s/%s" % (implementation, profile), flush=True)
    summary = None
    with log_path.open("w") as log:
        process = subprocess.Popen(
            command, cwd=ROOT, stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT, text=True, bufsize=1,
            start_new_session=True,
        )
        if process.stdout is None:
            raise RuntimeError("contract runner output was not captured")
        output_lines = Queue()

        def forward_output():
            try:
                for output_line in process.stdout:
                    output_lines.put(output_line)
            finally:
                output_lines.put(None)

        reader = Thread(target=forward_output, daemon=True)
        reader.start()
        deadline = time.monotonic() + timeout_seconds
        try:
            while True:
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    raise subprocess.TimeoutExpired(command, timeout_seconds)
                try:
                    line = output_lines.get(timeout=remaining)
                except Empty as error:
                    raise subprocess.TimeoutExpired(
                        command, timeout_seconds
                    ) from error
                if line is None:
                    break
                log.write(line)
                log.flush()
                print(line, end="", flush=True)
                match = re.match(
                    r"SUMMARY ([^/]+)/([^:]+): pass=(\d+) fail=(\d+) "
                    r"timeout=(\d+)$", line.rstrip(),
                )
                if match:
                    summary = match.groups()
            exit_code = process.wait(
                timeout=max(deadline - time.monotonic(), 0),
            )
        except subprocess.TimeoutExpired:
            terminate_process_group(process)
            reader.join(timeout=1)
            raise
        finally:
            terminate_process_group(process)
            reader.join(timeout=1)
            process.stdout.close()

    if summary is None:
        raise RuntimeError("%s/%s did not report a summary" % (
            implementation, profile,
        ))
    _, _, passed, failed, timed_out = summary
    return TargetResult(
        implementation, profile, int(passed), int(failed), int(timed_out),
        exit_code,
    )


def main(argv=None):
    parser = argparse.ArgumentParser()
    parser.add_argument("--output-dir", required=True, type=Path)
    parser.add_argument(
        "--implementation", choices=("c", "rust", "both"), default="both"
    )
    parser.add_argument("--c-readline-binary", type=Path)
    parser.add_argument("--c-no-readline-binary", type=Path)
    parser.add_argument("--rust-readline-binary", type=Path)
    parser.add_argument("--rust-no-readline-binary", type=Path)
    args = parser.parse_args(argv)
    output_dir = args.output_dir.resolve()
    output_dir.mkdir(parents=True, exist_ok=True)

    binaries = {
        "c": {
            "readline": args.c_readline_binary,
            "no-readline": args.c_no_readline_binary,
        },
        "rust": {
            "readline": args.rust_readline_binary,
            "no-readline": args.rust_no_readline_binary,
        },
    }
    implementations = (
        ("c", "rust") if args.implementation == "both"
        else (args.implementation,)
    )
    for implementation in implementations:
        for profile in PROFILES:
            binary = binaries[implementation][profile]
            if binary is None:
                parser.error(
                    "--%s-%s-binary is required for %s" % (
                        implementation, profile, args.implementation,
                    )
                )
            if not binary.is_file() or not os.access(binary, os.X_OK):
                parser.error("invalid binary: %s" % binary)

    results = []
    for implementation in implementations:
        for profile in PROFILES:
            results.append(run_target(
                implementation, profile,
                binaries[implementation][profile], output_dir,
            ))

    print("MATRIX SUMMARY")
    for result in results:
        print(
            "%s/%s: pass=%d fail=%d timeout=%d exit=%d" % (
                result.implementation, result.profile, result.passed,
                result.failed, result.timed_out, result.exit_code,
            )
        )
    return 1 if any(result.exit_code != 0 for result in results) else 0


if __name__ == "__main__":
    raise SystemExit(main())
