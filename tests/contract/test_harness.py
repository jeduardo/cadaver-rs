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

    def test_pty_readline_waits_until_input_echo_is_disabled(self):
        code = (
            "import os, termios, time; "
            "attrs=termios.tcgetattr(0); "
            "attrs[3] |= termios.ICANON | termios.ECHO; "
            "termios.tcsetattr(0, termios.TCSANOW, attrs); "
            "os.write(1, b'dav:!> '); time.sleep(.3); "
            "attrs=termios.tcgetattr(0); "
            "attrs[3] &= ~(termios.ICANON | termios.ECHO); "
            "termios.tcsetattr(0, termios.TCSANOW, attrs); "
            "data=os.read(0, 1024); os.write(1, b'received:'+data)"
        )
        result = run_program(
            self.binary, ["-c", code], bytes([*b"first", 10]),
            self.root, {}, True,
            2, input_prompt_pattern=br"dav:.*> ", wait_for_raw_mode=True,
        )
        self.assertFalse(result.timed_out)
        self.assertEqual(result.exit_code, 0)
        self.assertNotIn(
            b"first", result.terminal.split(b"received:")[0]
        )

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

    def test_pty_capture_finishes_after_child_exits(self):
        result = run_program(
            self.binary, ["-c", "print('finished')"], b"", self.root, {},
            True, 3,
        )

        self.assertFalse(result.timed_out)
        self.assertIn(b"finished", result.terminal)

    def test_pty_parent_exit_kills_descendant_holding_terminal(self):
        ready_file = self.root / "descendant-ready"
        marker = self.root / "descendant-marker"
        descendant = (
            "import pathlib,signal,time; "
            f"pathlib.Path({str(ready_file)!r}).write_text('ready'); "
            "signal.signal(signal.SIGTERM, signal.SIG_IGN); "
            "time.sleep(.7); "
            f"pathlib.Path({str(marker)!r}).write_text('late')"
        )
        code = chr(10).join((
            "import pathlib,subprocess,sys,time",
            f"subprocess.Popen([sys.executable, '-c', {descendant!r}])",
            f"ready=pathlib.Path({str(ready_file)!r})",
            "deadline=time.monotonic()+2",
            "while not ready.exists() and time.monotonic()<deadline:",
            "    time.sleep(.01)",
            "print('parent finished')",
        ))
        result = run_program(
            self.binary, ["-c", code], b"", self.root, {}, True, 2,
        )

        self.assertFalse(result.timed_out)
        self.assertIn(b"parent finished", result.terminal)
        time.sleep(1)
        self.assertFalse(marker.exists(), "PTY descendant survived parent exit")

    def test_pty_sends_each_line_after_a_new_prompt(self):
        code = (
            "import os, tty; tty.setraw(0); "
            "os.write(1, b'dav:!> '); first=os.read(0, 1); "
            "os.write(1, b'dav:!> '); rest=os.read(0, 1024); "
            "os.write(1, b'accepted:'+first+rest); "
            "os.write(1, b'dav:/collection/> '); "
            "second=os.read(0, 1024); os.write(1, b'accepted2:'+second)"
        )
        result = run_program(
            self.binary, ["-c", code], b"first\nsecond\n", self.root,
            {}, True, 2, input_prompt_pattern=rb"dav:[^\r\n]*> ",
        )

        self.assertFalse(result.timed_out)
        self.assertEqual(result.exit_code, 0)
        self.assertIn(b"accepted:first\n", result.terminal)
        self.assertIn(b"accepted2:second\n", result.terminal)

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
        missing = subprocess.run(
            [sys.executable, str(script), "--implementation", "c",
             "--binary", str(self.root / "missing"), "--profile", "bogus"],
            stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        )
        self.assertNotEqual(missing.returncode, 0)
        self.assertIn(b"invalid binary", missing.stderr)
        invalid_profile = subprocess.run(
            [sys.executable, str(script), "--implementation", "c",
             "--binary", str(self.binary), "--profile", "bogus"],
            stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        )
        self.assertNotEqual(invalid_profile.returncode, 0)
        self.assertIn(b"invalid profile: bogus", invalid_profile.stderr)
        missing_implementation = subprocess.run(
            [sys.executable, str(script), "--binary", str(self.binary),
             "--profile", "readline", "--case", "unknown"],
            stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        )
        self.assertNotEqual(missing_implementation.returncode, 0)
        self.assertIn(
            b"required: --implementation", missing_implementation.stderr
        )


if __name__ == "__main__":
    unittest.main()
