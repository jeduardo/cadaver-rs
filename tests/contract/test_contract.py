import tempfile
import unittest
from pathlib import Path

from cases import Case
from run import compare_result, fixture_directory, run_case
from harness import RunResult
from webdav_server import WebDAVServer


class ContractTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp())
        self.common = self.root / "common" / "sample"
        self.common.mkdir(parents=True)
        (self.common / "status.txt").write_bytes(b"0\n")
        (self.common / "stdout.txt").write_bytes(b"hello\n")
        (self.common / "stderr.txt").write_bytes(b"")
        self.case = Case("sample", (), b"", False, 2, 0, self.common)

    def tearDown(self):
        import shutil
        shutil.rmtree(self.root)

    def test_exact_output_and_status_mismatches_fail(self):
        good = RunResult(0, b"hello\n", b"", b"", False)
        compare_result(self.case, good, self.common)
        with self.assertRaises(AssertionError):
            compare_result(self.case, RunResult(0, b"hello\r\n", b"", b"", False), self.common)
        with self.assertRaises(AssertionError):
            compare_result(self.case, RunResult(1, b"hello\n", b"", b"", False), self.common)

    def test_profile_override_then_common_fallback(self):
        profile = self.root / "readline" / "sample"
        profile.mkdir(parents=True)
        (profile / "stdout.txt").write_bytes(b"override\n")
        self.assertEqual(fixture_directory(self.root, "readline", "sample"), profile)
        self.assertEqual(fixture_directory(self.root, "no-readline", "sample"), self.common)

    def test_outcome_callback_runs_and_default_does_not_rewrite(self):
        called = []
        case = Case("sample", (), b"", False, 2, 0, self.common,
                    outcome_checks=(lambda server, work: called.append((server, work)),))
        binary = self.root / "child"
        binary.write_text("#!/bin/sh\nprintf 'hello\\n'\n")
        binary.chmod(0o755)
        before = {p.name: p.read_bytes() for p in self.common.iterdir()}
        run_case(binary, case, self.root, "no-readline")
        self.assertEqual(len(called), 1)
        self.assertEqual({p.name: p.read_bytes() for p in self.common.iterdir()}, before)

    def test_case_fixture_dir_is_used_for_profile_selection(self):
        case_root = self.root / "case-fixtures"
        common = case_root / "common" / "sample"
        common.mkdir(parents=True)
        (common / "stdout.txt").write_bytes(b"hello\n")
        (common / "stderr.txt").write_bytes(b"")
        (common / "status.txt").write_bytes(b"0\n")
        profile = case_root / "readline" / "sample"
        profile.mkdir(parents=True)
        (profile / "stdout.txt").write_bytes(b"wrong profile\n")
        case = Case("sample", (), b"", False, 2, 0, common)
        binary = self.root / "child"
        binary.write_text("#!/bin/sh\nprintf 'hello\\n'\n")
        binary.chmod(0o755)
        run_case(binary, case, profile="no-readline")
        with self.assertRaises(AssertionError):
            run_case(binary, case, profile="readline")

    def test_timeout_and_status_mismatch_never_update_fixtures(self):
        for result in (RunResult(0, b"new\n", b"", b"", True),
                       RunResult(1, b"new\n", b"", b"", False)):
            before = {p.name: p.read_bytes() for p in self.common.iterdir()}
            with self.assertRaises(AssertionError):
                compare_result(self.case, result, self.common, update_fixtures=True)
            self.assertEqual({p.name: p.read_bytes() for p in self.common.iterdir()}, before)

    def test_preexisting_workspace_is_preserved(self):
        import run as runner
        workspace = runner.WORKSPACE
        workspace.mkdir(parents=True, exist_ok=True)
        sentinel = workspace / "sentinel"
        sentinel.write_bytes(b"keep")
        try:
            with self.assertRaises(FileExistsError):
                run_case(self.root / "missing", self.case)
            self.assertEqual(sentinel.read_bytes(), b"keep")
        finally:
            import shutil
            if workspace.exists():
                shutil.rmtree(workspace)

    def test_server_constructor_failure_removes_created_workspace(self):
        import run as runner
        from unittest.mock import patch

        with patch.object(runner, "WebDAVServer", side_effect=RuntimeError("constructor failed")):
            with self.assertRaisesRegex(RuntimeError, "constructor failed"):
                run_case(self.root / "missing", self.case)
        self.assertFalse(runner.WORKSPACE.exists())

    def test_missing_fixture_has_explicit_error(self):
        (self.common / "stdout.txt").unlink()
        with self.assertRaisesRegex(AssertionError, "missing fixture.*stdout.txt"):
            compare_result(self.case, RunResult(0, b"hello\n", b"", b"", False), self.common)

    def test_fixture_update_explicit(self):
        case = Case("sample", (), b"", False, 2, 0, self.common)
        result = RunResult(0, b"new\n", b"", b"", False)
        with self.assertRaises(AssertionError):
            compare_result(case, result, self.common)
        compare_result(case, result, self.common, update_fixtures=True)
        self.assertEqual((self.common / "stdout.txt").read_bytes(), b"new\n")

    def test_profile_update_promotes_difference_without_overwriting_common(self):
        from run import update_fixture_for_profile
        (self.common / "stdout.txt").write_bytes(b"readline\n")
        profile_root = self.root / "fixtures"
        common = profile_root / "common" / "sample"
        common.mkdir(parents=True)
        (common / "status.txt").write_bytes(b"0\n")
        (common / "stderr.txt").write_bytes(b"")
        (common / "stdout.txt").write_bytes(b"readline\n")
        target = update_fixture_for_profile(profile_root, "no-readline", "sample", {
            "status.txt": b"0\n", "stdout.txt": b"no readline\n", "stderr.txt": b""})
        self.assertEqual(target, profile_root / "no-readline" / "sample")
        self.assertEqual((common / "stdout.txt").read_bytes(), b"readline\n")
        update_fixture_for_profile(profile_root, "readline", "sample", {
            "status.txt": b"0\n", "stdout.txt": b"readline\n", "stderr.txt": b""})
        self.assertFalse((profile_root / "readline" / "sample").exists())


if __name__ == "__main__":
    unittest.main()
