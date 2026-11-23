"""Implementation-neutral subprocess and PTY capture for contract tests."""
from dataclasses import dataclass
import fcntl
import os
import errno
import re
from pathlib import Path
import pty
import select
import shutil
import struct
import subprocess
import termios
import time
from typing import Mapping, Sequence

from process_utils import terminate_process_group


@dataclass
class RunResult:
    exit_code: int
    stdout: bytes
    stderr: bytes
    terminal: bytes
    timed_out: bool


def run_program(binary: Path, arguments: Sequence[str], input_bytes: bytes,
                cwd: Path, env: Mapping[str, str | None], use_pty: bool,
                timeout_seconds: float = 15.0, setup=None,
                wait_for: bytes | None = None,
                input_prompt_pattern: bytes | None = None,
                wait_for_raw_mode: bool = False) -> RunResult:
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
            code = terminate_process_group(process)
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
    input_chunks = (
        input_bytes.splitlines(keepends=True)
        if input_prompt_pattern is not None else [input_bytes]
    )
    if not input_bytes:
        input_chunks = []
    prompt_pattern = (
        re.compile(input_prompt_pattern)
        if input_prompt_pattern is not None else None
    )
    chunk_index = 0
    chunk_offset = 0
    prompt_cursor = 0
    prompt_end = 0
    line_end_cursor = 0
    waiting_for_line_end = False
    input_ready = input_prompt_pattern is None and wait_for is None
    timed_out = False
    os.set_blocking(master, False)
    pty_eof = False
    try:
        while True:
            remaining = deadline - time.monotonic()
            if remaining <= 0 and process.poll() is None:
                timed_out = True
                terminate_process_group(process)
            readers = [master]
            if prompt_pattern is not None and not input_ready:
                if chunk_index == 0 and wait_for is not None:
                    marker_start = captured.find(wait_for, prompt_cursor)
                    if marker_start >= 0:
                        input_ready = True
                        prompt_end = marker_start + len(wait_for)
                else:
                    if waiting_for_line_end:
                        line_end = captured.find(b"\n", line_end_cursor)
                        if line_end >= 0:
                            waiting_for_line_end = False
                            prompt_cursor = line_end + 1
                    if not waiting_for_line_end:
                        match = prompt_pattern.search(captured, prompt_cursor)
                        if match is not None:
                            input_ready = True
                            prompt_end = match.end()
            elif wait_for is not None and wait_for in captured:
                input_ready = True
            has_input = chunk_index < len(input_chunks)
            terminal_ready = True
            if wait_for_raw_mode and input_ready and has_input:
                try:
                    terminal_attrs = termios.tcgetattr(master)
                    terminal_ready = not terminal_attrs[3] & (
                        termios.ICANON | termios.ECHO
                    )
                except OSError:
                    terminal_ready = False
            writers = (
                [master]
                if (input_ready and terminal_ready and has_input
                        and remaining > 0)
                else []
            )
            ready, writable, _ = select.select(
                readers, writers, [], min(max(remaining, 0), .05)
            )
            if writable:
                try:
                    chunk = input_chunks[chunk_index][chunk_offset:]
                    chunk_offset += os.write(master, chunk)
                    if chunk_offset == len(input_chunks[chunk_index]):
                        chunk_index += 1
                        chunk_offset = 0
                        if (prompt_pattern is not None
                                and chunk_index < len(input_chunks)):
                            input_ready = False
                            waiting_for_line_end = True
                            line_end_cursor = prompt_end
                except BlockingIOError:
                    pass
            if ready:
                try:
                    chunk = os.read(master, 65536)
                    if chunk:
                        captured.extend(chunk)
                    else:
                        pty_eof = True
                except OSError as exc:
                    if exc.errno == errno.EIO:
                        pty_eof = True
                    else:
                        raise
            if pty_eof or (process.poll() is not None and not ready):
                break
        return RunResult(process.wait(), b"", b"", bytes(captured), timed_out)
    finally:
        terminate_process_group(process)
        os.close(master)
