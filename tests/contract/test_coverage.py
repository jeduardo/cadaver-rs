import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import run_full


ROOT = Path(__file__).resolve().parents[2]
COVERAGE_SCRIPT = Path(__file__).with_name("coverage.py")
FAKE_TOOL = """#!/usr/bin/env python3
import json
import os
from pathlib import Path
import sys

name = Path(sys.argv[0]).name
arguments = sys.argv[1:]
log_path = Path(os.environ["FAKE_TOOL_LOG"])
with log_path.open("a") as log:
    log.write(json.dumps([name, *arguments]) + "\\n")
if os.environ.get("FAIL_TOOL") in (name, name + ":" + arguments[0]):
    raise SystemExit(7)
if name == "llvm-profdata":
    input_path = next(
        item.split("=", 1)[1]
        for item in arguments
        if item.startswith("--input-files=")
    )
    output_path = next(
        item.split("=", 1)[1]
        for item in arguments
        if item.startswith("--output=")
    )
    Path(output_path).write_text(Path(input_path).read_text())
elif arguments[0] == "report":
    print("coverage report")
elif arguments[0] == "export":
    print("TN:")
elif arguments[0] == "show":
    output_dir = next(
        item.split("=", 1)[1]
        for item in arguments
        if item.startswith("--output-dir=")
    )
    directory = Path(output_dir)
    directory.mkdir(parents=True, exist_ok=True)
    (directory / "index.html").write_text("report")
"""


class CoverageMergeTests(unittest.TestCase):
    def setUp(self):
        self.temporary_directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary_directory.cleanup)
        self.root = Path(self.temporary_directory.name) / "coverage run"
        self.root.mkdir()
        self.unit_profiles = self.root / "unit profiles"
        self.contract_profiles = self.root / "contract profiles"
        self.unit_profiles.mkdir()
        self.contract_profiles.mkdir()
        (self.unit_profiles / "unit.profraw").write_bytes(b"unit")
        (self.contract_profiles / "contract.profraw").write_bytes(b"contract")
        self.binary = self.root / "cadaver-rs binary"
        self.output = self.root / "merged output"
        self.log_path = self.root / "tool calls.jsonl"
        self.llvm_profdata = self.root / "llvm-profdata"
        self.llvm_cov = self.root / "llvm-cov"
        self.llvm_profdata.write_text(FAKE_TOOL)
        self.llvm_cov.write_text(FAKE_TOOL)
        self.llvm_profdata.chmod(0o755)
        self.llvm_cov.chmod(0o755)

    def run_merge(self, profile_dirs=None, fail_tool=None):
        profile_dirs = profile_dirs or [
            self.unit_profiles,
            self.contract_profiles,
        ]
        environment = os.environ.copy()
        environment["FAKE_TOOL_LOG"] = str(self.log_path)
        if fail_tool is not None:
            environment["FAIL_TOOL"] = fail_tool
        arguments = [
            sys.executable,
            str(COVERAGE_SCRIPT),
            "merge",
            "--binary",
            str(self.binary),
            "--llvm-profdata",
            str(self.llvm_profdata),
            "--llvm-cov",
            str(self.llvm_cov),
            "--output-dir",
            str(self.output),
        ]
        for profile_dir in profile_dirs:
            arguments.extend(("--profile-dir", str(profile_dir)))
        return subprocess.run(
            arguments,
            cwd=ROOT,
            env=environment,
            capture_output=True,
            text=True,
        )

    def tool_calls(self):
        return [
            json.loads(line)
            for line in self.log_path.read_text().splitlines()
        ]

    def test_merges_unit_and_contract_profiles_and_writes_reports(self):
        result = self.run_merge()

        self.assertEqual(result.returncode, 0, result.stderr)
        merged_profile = self.output / "merged.profdata"
        self.assertIn(str(self.unit_profiles / "unit.profraw"),
                      merged_profile.read_text())
        self.assertIn(str(self.contract_profiles / "contract.profraw"),
                      merged_profile.read_text())
        self.assertEqual(
            (self.output / "summary.txt").read_text(), "coverage report\n"
        )
        self.assertTrue((self.output / "html" / "index.html").is_file())

        calls = self.tool_calls()
        self.assertEqual(
            [(call[0], call[1]) for call in calls],
            [
                ("llvm-profdata", "merge"),
                ("llvm-cov", "report"),
                ("llvm-cov", "export"),
                ("llvm-cov", "show"),
            ],
        )
        self.assertTrue(any(
            argument.startswith("--include-filename-regex=")
            and "/src/" in argument
            for call in calls[1:]
            for argument in call
        ))

    def test_writes_lcov_for_merged_profile(self):
        result = self.run_merge()

        self.assertEqual(result.returncode, 0, result.stderr)
        lcov_path = self.output / "lcov.info"
        self.assertTrue(lcov_path.is_file())
        self.assertEqual(lcov_path.read_text(), "TN:\n")
        self.assertTrue(any(
            call[:5] == [
                "llvm-cov",
                "export",
                "--format=lcov",
                str(self.binary),
                "--instr-profile=" + str(self.output / "merged.profdata"),
            ]
            for call in self.tool_calls()
        ))

    def test_llvm_cov_export_failure_does_not_leave_lcov(self):
        result = self.run_merge(fail_tool="llvm-cov:export")

        self.assertEqual(result.returncode, 7)
        self.assertFalse((self.output / "lcov.info").exists())

    def test_empty_profile_directories_fail_before_running_llvm(self):
        empty_dir = self.root / "empty profiles"
        empty_dir.mkdir()

        result = self.run_merge(profile_dirs=[empty_dir])

        self.assertNotEqual(result.returncode, 0)
        self.assertIn(".profraw", result.stderr)
        self.assertFalse(self.log_path.exists())

    def test_profdata_tool_failure_is_returned(self):
        result = self.run_merge(fail_tool="llvm-profdata")

        self.assertEqual(result.returncode, 7)
        self.assertEqual(len(self.tool_calls()), 1)

    def test_llvm_cov_failure_is_returned(self):
        result = self.run_merge(fail_tool="llvm-cov")

        self.assertEqual(result.returncode, 7)
        self.assertEqual(len(self.tool_calls()), 2)

    def test_full_run_merges_profiles_from_rust_target_dir(self):
        rust_target_dir = self.root / "workspace" / "target" / "ci"
        coverage_dir = self.root / "runner-temp" / "coverage"
        unit_dir = rust_target_dir / "coverage" / "unit" / "readline"
        raw_dir = coverage_dir / "contract" / "readline" / "raw"
        binary = (
            rust_target_dir / "coverage" / "contract" / "readline"
            / "debug" / "cadaver-rs"
        )
        unit_dir.mkdir(parents=True)
        raw_dir.mkdir(parents=True)
        binary.parent.mkdir(parents=True)
        binary.touch()
        unit_profile = unit_dir / "unit.profraw"
        raw_profile = raw_dir / "contract.profraw"
        unit_profile.write_bytes(b"unit")
        raw_profile.write_bytes(b"contract")
        args = SimpleNamespace(
            coverage_dir=coverage_dir,
            rust_target_dir=rust_target_dir,
            llvm_profdata=self.llvm_profdata,
            llvm_cov=self.llvm_cov,
        )

        with patch.dict(os.environ, {"FAKE_TOOL_LOG": str(self.log_path)}):
            result = run_full.run_merge(args, "readline")

        output_dir = coverage_dir / "merged" / "readline"
        merged_profile = output_dir / "merged.profdata"
        self.assertEqual(result, 0)
        self.assertIn(str(unit_profile), merged_profile.read_text())
        self.assertIn(str(raw_profile), merged_profile.read_text())
        self.assertTrue(any(
            str(binary) in call for call in self.tool_calls()
        ))


if __name__ == "__main__":
    unittest.main()
