"""Implementation-neutral subprocess and PTY capture for contract tests."""
from dataclasses import dataclass
import fcntl
import os
import errno
import re
import resource
import signal
from pathlib import Path
import pty
import select
import shutil
import struct
import subprocess
import sys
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


CADAVER_PROMPT_MARKER = b"\n\x00cadaver-prompt\x00"
CADAVER_PROMPT_PATTERN = re.compile(
    rb"\n(?:\r?\x1b\[[0-?]*[ -/]*[@-~])*\r?dav:[^\r\n]*?(?:> |\? )"
)


def marker_seen(marker, captured):
    if marker is None:
        return True
    if marker == CADAVER_PROMPT_MARKER:
        return CADAVER_PROMPT_PATTERN.search(captured) is not None
    return marker in captured


def run_program(binary: Path, arguments: Sequence[str], input_bytes: bytes,
                cwd: Path, env: Mapping[str, str | None], use_pty: bool,
                timeout_seconds: float = 15.0, setup=None,
                wait_for: bytes | None = None,
                input_prompt_pattern: bytes | None = None,
                wait_for_raw_mode: bool = False,
                interactive_inputs: Sequence[tuple[bytes | None, bytes]] = (),
                interactive_signals: Sequence[tuple[bytes, int]] = (),
                terminal_columns: int = 80, fd_limit: int | None = None,
                process_limit: int | None = None,
                fd_limit_after_connect: int | None = None) -> RunResult:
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
    executable = str(binary)
    if fd_limit is not None or process_limit is not None:
        limiter = Path(__file__).with_name("helpers") / "limited-exec.py"
        args = [
            sys.executable, str(limiter), str(fd_limit or 0),
            str(process_limit or 0), str(Path(binary).resolve()),
            *map(str, arguments),
        ]
        executable = None
    if not use_pty:
        if interactive_inputs or interactive_signals:
            raise ValueError("interactive input requires a PTY")
        if fd_limit_after_connect is not None:
            raise ValueError("fd_limit_after_connect requires a PTY")
        process = subprocess.Popen(args, executable=executable, cwd=str(work), env=child_env,
                                   stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True)
        try:
            out, err = process.communicate(input_bytes, timeout=timeout_seconds)
            return RunResult(process.returncode, out, err, b"", False)
        except subprocess.TimeoutExpired as exc:
            code = terminate_process_group(process)
            out, err = process.communicate()
            return RunResult(code, out, err, b"", True)

    master, slave = pty.openpty()
    fcntl.ioctl(
        slave, termios.TIOCSWINSZ,
        struct.pack("HHHH", 24, terminal_columns, 0, 0),
    )
    attrs = termios.tcgetattr(slave)
    attrs[3] |= termios.ECHO
    termios.tcsetattr(slave, termios.TCSANOW, attrs)
    pty_helper = Path(__file__).with_name("helpers") / "pty-exec.py"
    command = [executable, *args[1:]] if executable else args
    pty_args = [sys.executable, str(pty_helper), *command]
    try:
        process = subprocess.Popen(pty_args, cwd=str(work), env=child_env,
                                   stdin=slave, stdout=slave, stderr=slave,
                                   close_fds=True, start_new_session=True)
    except BaseException:
        os.close(master)
        os.close(slave)
        raise
    os.close(slave)
    captured = bytearray()
    deadline = time.monotonic() + timeout_seconds
    staged_inputs = tuple(interactive_inputs)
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
    staged_index = 0
    staged_offset = 0
    staged_cursor = 0
    signal_steps = tuple(interactive_signals)
    signals_sent = set()
    fd_limit_applied = False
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
            if staged_inputs:
                while (
                    staged_index < len(staged_inputs)
                    and not staged_inputs[staged_index][1]
                ):
                    staged_index += 1
                    staged_cursor = len(captured)
                if staged_index < len(staged_inputs):
                    marker, _chunk = staged_inputs[staged_index]
                    input_ready = marker_seen(
                        marker, captured[staged_cursor:]
                    )
                else:
                    input_ready = False
            elif prompt_pattern is not None and not input_ready:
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
            has_input = (
                staged_index < len(staged_inputs)
                if staged_inputs else chunk_index < len(input_chunks)
            )
            terminal_ready = True
            if wait_for_raw_mode and input_ready and has_input:
                marker = (
                    staged_inputs[staged_index][0]
                    if staged_inputs else None
                )
                if not staged_inputs:
                    required_terminal_flags = (
                        termios.ICANON | termios.ECHO
                    )
                elif marker and b"password" in marker.lower():
                    required_terminal_flags = termios.ECHO
                elif (
                    marker == CADAVER_PROMPT_MARKER
                    or marker and marker.startswith(b"dav:")
                    or marker and marker.startswith(b"Enter ")
                    or marker and b"username" in marker.lower()
                    or marker and len(marker) == 1
                ):
                    required_terminal_flags = termios.ICANON | termios.ECHO
                else:
                    required_terminal_flags = 0
                try:
                    terminal_attrs = termios.tcgetattr(master)
                    terminal_ready = not terminal_attrs[3] & (
                        required_terminal_flags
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
                    if staged_inputs:
                        chunk = staged_inputs[staged_index][1]
                        staged_offset += os.write(
                            master, chunk[staged_offset:]
                        )
                        if staged_offset == len(chunk):
                            staged_index += 1
                            staged_offset = 0
                            staged_cursor = len(captured)
                    else:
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
            if (
                fd_limit_after_connect is not None
                and not fd_limit_applied
                and b"dav:/> " in captured
                and process.poll() is None
            ):
                if not hasattr(resource, "prlimit"):
                    raise NotImplementedError(
                        "fd_limit_after_connect needs resource.prlimit"
                    )
                resource.prlimit(
                    process.pid, resource.RLIMIT_NOFILE,
                    (fd_limit_after_connect, fd_limit_after_connect),
                )
                fd_limit_applied = True
            for index, (marker, signum) in enumerate(signal_steps):
                if index in signals_sent or marker not in captured:
                    continue
                try:
                    os.kill(process.pid, signum)
                except ProcessLookupError:
                    pass
                signals_sent.add(index)
            if pty_eof or (process.poll() is not None and not ready):
                break
        return RunResult(process.wait(), b"", b"", bytes(captured), timed_out)
    finally:
        terminate_process_group(process)
        os.close(master)
