#!/usr/bin/env python3
"""Deterministic editor used by CLI contract cases."""
import os
import sys
from pathlib import Path

for name in sys.argv[1:]:
    path = Path(name)
    path.write_bytes(path.read_bytes() + b"edited\n")
    os.utime(path, (path.stat().st_mtime + 2, path.stat().st_mtime + 2))
