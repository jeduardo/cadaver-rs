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

    def test_pty_waits_for_raw_mode_at_readline_external_prompts(self):
        prompt = b"Enter locktoken: "
        code = (
            "import os,termios,time; "
            "attrs=termios.tcgetattr(0); "
            "attrs[3]|=termios.ICANON|termios.ECHO; "
            "termios.tcsetattr(0,termios.TCSANOW,attrs); "
            "os.write(1,%r); time.sleep(.1); "
            "attrs=termios.tcgetattr(0); "
            "attrs[3]&=~(termios.ICANON|termios.ECHO); "
            "termios.tcsetattr(0,termios.TCSANOW,attrs); "
            "data=os.read(0,1024); "
            "os.write(1,b'received:'+str(len(data)).encode())"
        ) % prompt
        result = run_program(
            self.binary, ["-c", code], b"", self.root, {}, True, 2,
            wait_for_raw_mode=True,
            interactive_inputs=((prompt, b"\n"),),
        )

        self.assertFalse(result.timed_out)
        self.assertEqual(result.exit_code, 0)
        self.assertNotIn(prompt + b"\r\n", result.terminal)
        self.assertIn(b"received:1", result.terminal)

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

    def test_readline_keys_wait_for_each_echoed_character(self):
        from run import readline_key_steps

        steps = readline_key_steps(((b"Username: ", b"ann" + bytes([10])),))

        self.assertEqual(
            steps,
            (
                (b"Username: ", b"a"),
                (b"a", b"n"),
                (b"n", b"n"),
                (b"n", bytes([13])),
            ),
        )

    def test_c_readline_keeps_external_prompt_lines_grouped(self):
        from run import readline_key_steps

        inputs = (
            (b"Password: ", b"secret\n"),
            (b"Continue? ", b"y\n"),
        )

        self.assertEqual(
            readline_key_steps(inputs, preserve_external_prompts=True),
            ((b"Password: ", b"secret\n"), (b"Continue? ", b"y\n")),
        )
        self.assertEqual(
            readline_key_steps(inputs)[-2:],
            ((b"Continue? ", b"y"), (b"y", b"\r")),
        )

    def test_pty_child_has_a_controlling_terminal(self):
        code = (
            "import os; fd=os.open('/dev/tty', os.O_RDWR); "
            "print(os.isatty(fd)); os.close(fd)"
        )
        result = run_program(
            self.binary, ["-c", code], b"", self.root, {}, True, 3,
        )

        self.assertEqual(result.exit_code, 0)
        self.assertIn(b"True", result.terminal)

    def test_pty_sends_staged_input_after_each_marker(self):
        code = (
            "import sys; print('first>',end='',flush=True); "
            "first=sys.stdin.readline().strip(); "
            "print('second>',end='',flush=True); "
            "second=sys.stdin.readline().strip(); "
            "print('got:'+first+'/'+second)"
        )
        result = run_program(
            self.binary, ["-c", code], b"", self.root, {}, True, 3,
            interactive_inputs=((b"first>", b"one\n"),
                                (b"second>", b"two\n")),
        )

        self.assertFalse(result.timed_out)
        self.assertIn(b"got:one/two", result.terminal)

    def test_pty_sends_signal_after_output_marker(self):
        code = (
            "import signal,sys; "
            "signal.signal(signal.SIGINT, lambda *_: "
            "(print('interrupted',flush=True), sys.exit(0))); "
            "print('ready>',end='',flush=True); sys.stdin.read()"
        )
        result = run_program(
            self.binary, ["-c", code], b"", self.root, {}, True, 3,
            interactive_signals=((b"ready>", signal.SIGINT),),
        )

        self.assertFalse(result.timed_out)
        self.assertIn(b"interrupted", result.terminal)

    def test_pty_terminal_columns_can_be_configured(self):
        result = run_program(
            self.binary,
            ["-c", "import os; print(os.get_terminal_size().columns)"],
            b"", self.root, {}, True, 3, terminal_columns=132,
        )

        self.assertEqual(result.exit_code, 0)
        self.assertIn(b"132", result.terminal)

    def test_child_process_limit_can_be_set(self):
        code = (
            "import resource; "
            "print(resource.getrlimit(resource.RLIMIT_NPROC)[0])"
        )
        result = run_program(
            self.binary, ["-c", code], b"", self.root, {}, False, 3,
            process_limit=25,
        )

        self.assertEqual(result.exit_code, 0)
        self.assertEqual(result.stdout, b"25\n")

    def test_child_file_descriptor_limit_can_be_set(self):
        code = (
            "import resource; "
            "print(resource.getrlimit(resource.RLIMIT_NOFILE)[0])"
        )
        result = run_program(
            self.binary, ["-c", code], b"", self.root, {}, False, 3,
            fd_limit=32,
        )

        self.assertEqual(result.exit_code, 0)
        self.assertEqual(result.stdout, b"32\n")

    def test_pty_input_handles_canonical_password_and_confirmation_prompts(self):
        prompts = ((b"Password: ", False), (b"Continue? ", True))
        for prompt, echo_enabled in prompts:
            echo_flag = "|=termios.ECHO" if echo_enabled else "&=~termios.ECHO"
            code = (
                "import sys,termios; attrs=termios.tcgetattr(0); "
                "attrs[3]|=termios.ICANON; attrs[3]" + echo_flag + "; "
                "termios.tcsetattr(0,termios.TCSANOW,attrs); "
                "print(%r,end='',flush=True); "
                "print('got:'+sys.stdin.readline().strip())" % prompt.decode()
            )
            result = run_program(
                self.binary, ["-c", code], b"", self.root, {}, True, 2,
                wait_for_raw_mode=True,
                interactive_inputs=((prompt, b"answer\n"),),
            )

            self.assertFalse(result.timed_out)
            self.assertIn(b"got:answer", result.terminal)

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

    def test_group_signal_permission_error_falls_back_to_child(self):
        from unittest.mock import patch
        from process_utils import terminate_process_group

        process = subprocess.Popen(
            [sys.executable, "-c", "import time; time.sleep(30)"],
            start_new_session=True,
        )
        try:
            with patch(
                "process_utils.os.killpg",
                side_effect=PermissionError(1, "Operation not permitted"),
            ):
                code = terminate_process_group(process)
            self.assertIsNotNone(code)
        finally:
            if process.poll() is None:
                process.kill()
                process.wait()

    def test_group_kill_permission_error_falls_back_to_child(self):
        from unittest.mock import patch
        from process_utils import terminate_process_group

        process = subprocess.Popen(
            [
                sys.executable,
                "-c",
                "import signal,time; signal.signal(signal.SIGTERM, "
                "signal.SIG_IGN); time.sleep(30)",
            ],
            start_new_session=True,
        )
        try:
            with patch(
                "process_utils.os.killpg",
                side_effect=[
                    None,
                    PermissionError(1, "Operation not permitted"),
                ],
            ):
                terminate_process_group(process)
            self.assertIsNotNone(process.wait(timeout=2))
        finally:
            if process.poll() is None:
                process.kill()
                process.wait()

    def test_reused_group_id_after_exit(self):
        from unittest.mock import patch
        from process_utils import terminate_process_group

        class CompletedProcess:
            pid = 1

            def poll(self):
                return 0

            def wait(self, timeout=None):
                return 0

        with patch(
            "process_utils.os.killpg",
            side_effect=PermissionError(1, "Operation not permitted"),
        ):
            self.assertEqual(
                terminate_process_group(CompletedProcess()), 0
            )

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
