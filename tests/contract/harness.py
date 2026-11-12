"""Implementation-neutral subprocess and PTY capture for contract tests."""
from dataclasses import dataclass
import fcntl
import os
import errno
import signal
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
    try:
        os.killpg(process.pid, signal.SIGTERM)
    except ProcessLookupError:
        pass
    try:
        code = process.wait(timeout=0.25)
    except subprocess.TimeoutExpired:
        code = None
    try:
        os.killpg(process.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    return process.wait() if code is None else code


def run_program(binary: Path, arguments: Sequence[str], input_bytes: bytes,
                cwd: Path, env: Mapping[str, str | None], use_pty: bool,
                timeout_seconds: float = 15.0, setup=None,
                wait_for: bytes | None = None) -> RunResult:
    cwd = Path(cwd)
    home, work = cwd / "home", cwd / "work"
    for directory in (home, work):
        if directory.exists():
            shutil.rmtree(directory)
        directory.mkdir(parents=True)
    if setup is not None:
        setup(home, work)
    child_env = os.environ.copy()
    for key, value in env.items():
        if value is None:
            child_env.pop(key, None)
        else:
            child_env[key] = value
    child_env.update({"HOME": str(home), "TERM": "xterm", "LC_ALL": "C.UTF-8", "LANG": "C.UTF-8"})
    if "HOME" in env and env["HOME"] is None:
        child_env.pop("HOME", None)
    args = ["cadaver", *map(str, arguments)]
    if not use_pty:
        process = subprocess.Popen(args, executable=str(binary), cwd=str(work), env=child_env,
                                   stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True)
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
    try:
        process = subprocess.Popen(args, executable=str(binary), cwd=str(work), env=child_env,
                                   stdin=slave, stdout=slave, stderr=slave, close_fds=True,
                                   start_new_session=True)
    except BaseException:
        os.close(master)
        os.close(slave)
        raise
    os.close(slave)
    captured = bytearray()
    deadline = time.monotonic() + timeout_seconds
    sent = 0
    timed_out = False
    marker_seen = wait_for is None
    os.set_blocking(master, False)
    pty_eof = False
    try:
        while True:
            remaining = deadline - time.monotonic()
            if remaining <= 0 and process.poll() is None:
                timed_out = True
                _terminate(process)
            readers = [master]
            if wait_for is not None and wait_for in captured:
                marker_seen = True
            writers = [master] if marker_seen and sent < len(input_bytes) and remaining > 0 else []
            ready, writable, _ = select.select(readers, writers, [], min(max(remaining, 0), .05))
            if writable:
                try:
                    chunk = input_bytes[sent:]
                    sent += os.write(master, chunk)
                except BlockingIOError:
                    pass
            if ready:
                try:
                    chunk = os.read(master, 65536)
                    if chunk:
                        captured.extend(chunk)
                except OSError as exc:
                    if exc.errno == errno.EIO:
                        pty_eof = True
                    else:
                        raise
            if pty_eof or (process.poll() is not None and not ready):
                break
        return RunResult(process.wait(), b"", b"", bytes(captured), timed_out)
    finally:
        if process.poll() is None:
            _terminate(process)
        os.close(master)
