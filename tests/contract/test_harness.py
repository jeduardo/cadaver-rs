import os
import signal
import subprocess
import sys
import tempfile
import time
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

    def test_environment_removal_and_setup_callback(self):
        marker = self.root / "setup-marker"
        setup = lambda home, work: marker.write_text(str(home))
        code = "import os,pathlib; print('HOME=' + str('HOME' in os.environ)); print(pathlib.Path(%r).read_text())" % str(marker)
        result = run_program(self.binary, ["-c", code], b"", self.root,
                             {"HOME": None}, False, 3, setup=setup)
        self.assertEqual(result.exit_code, 0)
        self.assertIn(b"HOME=False", result.stdout)
        self.assertIn(str(self.root / "home").encode(), result.stdout)

    def test_pty_wait_for_marker_before_sending_input(self):
        code = "import sys; print('READY>', end='', flush=True); print('got:'+sys.stdin.readline().strip())"
        result = run_program(
            self.binary, ["-c", code], b"hello\n", self.root, {}, True, 3,
            wait_for=b"READY>",
        )
        self.assertIn(b"READY>", result.terminal)
        self.assertIn(b"got:hello", result.terminal)

    def test_pty_capture_echo_and_status(self):
        result = run_program(self.binary, ["-c", "import sys; line=sys.stdin.readline(); print('got:'+line.strip()); sys.exit(9)"], b"hello\n", self.root, {}, True, 3)
        self.assertIn(b"hello\r\n", result.terminal)
        self.assertIn(b"got:hello", result.terminal)
        self.assertEqual(result.exit_code, 9)

    def test_timeout_reaps_child_and_kills_descendant(self):
        marker = self.root / "descendant-marker"
        pid_file = self.root / "child.pid"
        descendant = "import pathlib,signal,time; signal.signal(signal.SIGTERM, signal.SIG_IGN); time.sleep(.7); pathlib.Path(%r).write_text('late')" % str(marker)
        code = "import os,pathlib,subprocess,time; pathlib.Path(%r).write_text(str(os.getpid())); subprocess.Popen([%r,'-c',%r]); time.sleep(30)" % (str(pid_file), str(self.binary), descendant)
        result = run_program(self.binary, ["-c", code], b"", self.root, {}, False, 0.2)
        self.assertTrue(result.timed_out)
        self.assertIsNotNone(result.exit_code)
        with self.assertRaises(ProcessLookupError):
            os.kill(int(pid_file.read_text()), 0)
        time.sleep(1)
        self.assertFalse(marker.exists(), "descendant survived process-group timeout cleanup")

    def test_pty_large_unread_input_times_out_bounded(self):
        started = __import__('time').monotonic()
        result = run_program(self.binary, ["-c", "import time; time.sleep(30)"], b"x" * (4 * 1024 * 1024), self.root, {}, True, 0.2)
        elapsed = __import__('time').monotonic() - started
        self.assertTrue(result.timed_out)
        self.assertLess(elapsed, 2.0)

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
