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

    def test_fixture_update_explicit(self):
        case = Case("sample", (), b"", False, 2, 0, self.common)
        result = RunResult(0, b"new\n", b"", b"", False)
        with self.assertRaises(AssertionError):
            compare_result(case, result, self.common)
        compare_result(case, result, self.common, update_fixtures=True)
        self.assertEqual((self.common / "stdout.txt").read_bytes(), b"new\n")


if __name__ == "__main__":
    unittest.main()
