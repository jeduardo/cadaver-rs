#!/usr/bin/env python3
"""Deterministic pager used by CLI contract cases."""
import sys

sys.stdout.buffer.write(sys.stdin.buffer.read())
