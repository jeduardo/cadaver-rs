#!/usr/bin/env python3
"""Mark pager startup and copy its input to stdout."""
import sys

sys.stdout.write("PAGER_CHILD_READY\n")
sys.stdout.flush()
sys.stdout.buffer.write(sys.stdin.buffer.read())
