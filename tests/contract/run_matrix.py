#!/usr/bin/env python3
"""Build and run the contract matrix for both client implementations."""
import argparse
from dataclasses import dataclass
from pathlib import Path
from queue import Empty, Queue
import re
import shutil
import subprocess
import sys
from threading import Thread
import time

import build_profiles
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


def build_c_profiles(output_dir):
    source_dir = build_profiles.prepare_source(output_dir)
    readline = build_profiles.build_profile(
        source_dir, output_dir, "readline", []
    )
    readline_config = (readline / "config.h").read_text()
    if "#define HAVE_LIBREADLINE 1" not in readline_config:
        raise RuntimeError("C readline profile did not detect readline")

    no_readline = build_profiles.build_profile(
        source_dir, output_dir, "no-readline", ["--disable-readline"]
    )
    no_readline_config = (no_readline / "config.h").read_text()
    if "#define HAVE_LIBREADLINE 1" in no_readline_config:
        raise RuntimeError("C no-readline profile enabled readline")

    return {
        "readline": readline / "cadaver",
        "no-readline": no_readline / "cadaver",
    }


def build_rust_profiles(output_dir):
    cargo = shutil.which("cargo")
    if cargo is None:
        raise RuntimeError("cargo was not found in PATH")

    binaries = {}
    for profile in PROFILES:
        target_dir = output_dir / profile
        command = [
            cargo, "build", "--locked", "--manifest-path",
            str(ROOT / "Cargo.toml"), "--target-dir", str(target_dir),
        ]
        if profile == "no-readline":
            command.append("--no-default-features")
        build_profiles.run(
            command, cwd=ROOT,
            timeout_seconds=build_profiles.BUILD_TIMEOUT_SECONDS,
        )
        binary = target_dir / "debug" / "cadaver-rs"
        if not binary.is_file():
            raise RuntimeError("Rust build did not create %s" % binary)
        binaries[profile] = binary
    return binaries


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
    args = parser.parse_args(argv)
    output_dir = args.output_dir.resolve()
    output_dir.mkdir(parents=True, exist_ok=True)

    c_binaries = build_c_profiles(output_dir / "c")
    rust_binaries = build_rust_profiles(output_dir / "rust")
    binaries = {
        ("c", profile): c_binaries[profile] for profile in PROFILES
    }
    binaries.update({
        ("rust", profile): rust_binaries[profile] for profile in PROFILES
    })

    results = []
    for implementation in ("c", "rust"):
        for profile in PROFILES:
            results.append(run_target(
                implementation, profile,
                binaries[(implementation, profile)], output_dir,
            ))

    print("MATRIX SUMMARY")
    for result in results:
        print(
            "%s/%s: pass=%d fail=%d timeout=%d" % (
                result.implementation, result.profile, result.passed,
                result.failed, result.timed_out,
            )
        )
    return 1 if any(result.exit_code != 0 for result in results) else 0


if __name__ == "__main__":
    raise SystemExit(main())
