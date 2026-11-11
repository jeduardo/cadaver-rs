#!/usr/bin/env python3
"""Configure and build cadaver with and without readline support."""

import argparse
import pathlib
import subprocess


ROOT = pathlib.Path(__file__).resolve().parents[2]
COMMON_OPTIONS = ["--disable-nls", "--with-included-neon", "--with-ssl=openssl"]


def run(command, cwd):
    subprocess.run(command, cwd=cwd, check=True)


def build_profile(output_dir, name, options):
    build_dir = output_dir / name
    build_dir.mkdir(parents=True, exist_ok=True)
    run([str(ROOT / "configure"), *COMMON_OPTIONS, *options], cwd=build_dir)
    run(["make", "-j2", "cadaver"], cwd=build_dir)
    return build_dir


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--output-dir", required=True, type=pathlib.Path)
    args = parser.parse_args()
    output_dir = args.output_dir.resolve()
    output_dir.mkdir(parents=True, exist_ok=True)

    enabled = build_profile(output_dir, "readline", [])
    config = (enabled / "config.h").read_text()
    if "#define HAVE_LIBREADLINE 1" not in config:
        raise RuntimeError("readline profile did not detect readline")
    fallback = build_profile(output_dir, "no-readline", ["--disable-readline"])

    print(enabled / "cadaver")
    print(fallback / "cadaver")


if __name__ == "__main__":
    main()
