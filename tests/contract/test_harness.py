import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from harness import run_program


class HarnessTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp(prefix="cadaver-harness-test-"))
        self.binary = Path(sys.executable)

    def tearDown(self):
        import shutil
        shutil.rmtree(self.root)

    def test_pipe_capture_and_status(self):
        result = run_program(self.binary, ["-c", "import sys; print('out'); print('err', file=sys.stderr); sys.exit(7)"], b"", self.root, {}, False, 3)
        self.assertEqual((result.stdout, result.stderr, result.exit_code), (b"out\n", b"err\n", 7))
        self.assertFalse(result.timed_out)

    def test_pty_capture_echo_and_status(self):
        result = run_program(self.binary, ["-c", "import sys; line=sys.stdin.readline(); print('got:'+line.strip()); sys.exit(9)"], b"hello\n", self.root, {}, True, 3)
        self.assertIn(b"hello\r\n", result.terminal)
        self.assertIn(b"got:hello", result.terminal)
        self.assertEqual(result.exit_code, 9)

    def test_timeout_reaps_child(self):
        marker = self.root / "child-alive"
        code = "import pathlib,time; pathlib.Path(%r).write_text('yes'); time.sleep(30)" % str(marker)
        result = run_program(self.binary, ["-c", code], b"", self.root, {}, False, 0.2)
        self.assertTrue(result.timed_out)
        self.assertIsNotNone(result.exit_code)

    def test_cli_rejects_invalid_binary_and_profile(self):
        script = Path(__file__).with_name("run.py")
        missing = subprocess.run([sys.executable, str(script), "--binary", str(self.root / "missing"), "--profile", "bogus"], stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        self.assertNotEqual(missing.returncode, 0)
        self.assertIn(b"invalid binary", missing.stderr)
        invalid_profile = subprocess.run([sys.executable, str(script), "--binary", str(self.binary), "--profile", "bogus"], stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        self.assertNotEqual(invalid_profile.returncode, 0)
        self.assertIn(b"invalid profile: bogus", invalid_profile.stderr)


if __name__ == "__main__":
    unittest.main()
