#!/usr/bin/env python3
"""Run a command with the inherited PTY as its controlling terminal."""
import fcntl
import os
import sys
import termios


if len(sys.argv) < 2:
    raise SystemExit("usage: pty-exec.py COMMAND [ARGUMENT ...]")

command = sys.argv[1]
fcntl.ioctl(0, termios.TIOCSCTTY, 0)
os.execv(command, [command, *sys.argv[2:]])
