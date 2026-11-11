"""Implementation-neutral subprocess and PTY capture for contract tests."""
from dataclasses import dataclass
import fcntl
import os
from pathlib import Path
import pty
import select
import shutil
import struct
import subprocess
import termios
import time
from typing import Mapping, Sequence


@dataclass
class RunResult:
    exit_code: int
    stdout: bytes
    stderr: bytes
    terminal: bytes
    timed_out: bool


def _terminate(process: subprocess.Popen) -> int:
    if process.poll() is None:
        process.terminate()
        try:
            return process.wait(timeout=1)
        except subprocess.TimeoutExpired:
            process.kill()
    return process.wait()


def run_program(binary: Path, arguments: Sequence[str], input_bytes: bytes,
                cwd: Path, env: Mapping[str, str], use_pty: bool,
                timeout_seconds: float = 15.0) -> RunResult:
    cwd = Path(cwd)
    home, work = cwd / "home", cwd / "work"
    for directory in (home, work):
        if directory.exists():
            shutil.rmtree(directory)
        directory.mkdir(parents=True)
    child_env = os.environ.copy()
    child_env.update(env)
    child_env.update({"HOME": str(home), "TERM": "xterm", "LC_ALL": "C", "LANG": "C"})
    args = ["cadaver", *map(str, arguments)]
    if not use_pty:
        process = subprocess.Popen(args, executable=str(binary), cwd=str(work), env=child_env,
                                   stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        try:
            out, err = process.communicate(input_bytes, timeout=timeout_seconds)
            return RunResult(process.returncode, out, err, b"", False)
        except subprocess.TimeoutExpired as exc:
            code = _terminate(process)
            out, err = process.communicate()
            return RunResult(code, out, err, b"", True)

    master, slave = pty.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))
    attrs = termios.tcgetattr(slave)
    attrs[3] |= termios.ECHO
    termios.tcsetattr(slave, termios.TCSANOW, attrs)
    process = subprocess.Popen(args, executable=str(binary), cwd=str(work), env=child_env,
                               stdin=slave, stdout=slave, stderr=slave, close_fds=True)
    os.close(slave)
    captured = bytearray()
    deadline = time.monotonic() + timeout_seconds
    sent = False
    timed_out = False
    pty_eof = False
    try:
        while True:
            if not sent and input_bytes:
                os.write(master, input_bytes)
                sent = True
            remaining = deadline - time.monotonic()
            if remaining <= 0 and process.poll() is None:
                timed_out = True
                _terminate(process)
            ready, _, _ = select.select([master], [], [], min(max(remaining, 0), .05))
            if ready:
                try:
                    chunk = os.read(master, 65536)
                    if chunk:
                        captured.extend(chunk)
                except OSError:
                    pty_eof = True
            if pty_eof or (process.poll() is not None and not ready):
                break
        return RunResult(process.wait(), b"", b"", bytes(captured), timed_out)
    finally:
        if process.poll() is None:
            _terminate(process)
        os.close(master)
