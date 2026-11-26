#!/usr/bin/env python3
"""Configure and build cadaver with and without readline support."""

import argparse
import os
import pathlib
import shutil
import subprocess
import sys

from process_utils import terminate_process_group


ROOT = pathlib.Path(__file__).resolve().parents[2]
BUILD_TIMEOUT_SECONDS = 1800
C_SOURCE = ROOT / "upstream" / "cadaver"
READLINE_PATCH = ROOT / "tests/contract/patches/readline-profile.patch"
COMMON_OPTIONS = ["--disable-nls", "--with-included-neon", "--with-ssl=openssl"]


def configure_macos_openssl():
    if sys.platform != "darwin" or os.environ.get("PKG_CONFIG_PATH"):
        return

    brew = shutil.which("brew")
    if brew is None:
        return

    try:
        result = subprocess.run(
            [brew, "--prefix", "openssl@3"],
            capture_output=True,
            check=False,
            text=True,
        )
    except OSError:
        return
    if result.returncode != 0:
        return

    pkg_config_dir = pathlib.Path(result.stdout.strip()) / "lib/pkgconfig"
    if pkg_config_dir.is_dir():
        os.environ["PKG_CONFIG_PATH"] = str(pkg_config_dir)


def run(command, cwd, timeout_seconds=BUILD_TIMEOUT_SECONDS):
    process = subprocess.Popen(command, cwd=cwd, start_new_session=True)
    try:
        return_code = process.wait(timeout=timeout_seconds)
    except subprocess.TimeoutExpired:
        terminate_process_group(process)
        raise
    if return_code != 0:
        raise subprocess.CalledProcessError(return_code, command)


def prepare_source(output_dir, source_root=C_SOURCE, run_command=run):
    if not (source_root / "neon" / "macros").is_dir():
        raise RuntimeError(
            "initialize the C submodule recursively before building profiles"
        )

    output_dir.mkdir(parents=True, exist_ok=True)
    source_dir = output_dir / "source"
    shutil.rmtree(source_dir, ignore_errors=True)
    shutil.copytree(
        source_root, source_dir, ignore=shutil.ignore_patterns(".git")
    )
    run_command(
        ["git", "apply", "--unidiff-zero", str(READLINE_PATCH)], cwd=source_dir
    )
    if not (source_dir / "configure").is_file():
        run_command([str(source_dir / "autogen.sh")], cwd=source_dir)
    return source_dir


def build_profile(source_dir, output_dir, name, options):
    build_dir = output_dir / name
    build_dir.mkdir(parents=True, exist_ok=True)
    run(
        [str(source_dir / "configure"), *COMMON_OPTIONS, *options], cwd=build_dir
    )
    run(["make", "-j2", "cadaver"], cwd=build_dir)
    return build_dir


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--output-dir", required=True, type=pathlib.Path)
    args = parser.parse_args()
    configure_macos_openssl()
    output_dir = args.output_dir.resolve()
    output_dir.mkdir(parents=True, exist_ok=True)
    source_dir = prepare_source(output_dir)

    enabled = build_profile(source_dir, output_dir, "readline", [])
    config = (enabled / "config.h").read_text()
    if "#define HAVE_LIBREADLINE 1" not in config:
        raise RuntimeError("readline profile did not detect readline")
    fallback = build_profile(
        source_dir, output_dir, "no-readline", ["--disable-readline"]
    )

    print(enabled / "cadaver")
    print(fallback / "cadaver")


if __name__ == "__main__":
    main()
