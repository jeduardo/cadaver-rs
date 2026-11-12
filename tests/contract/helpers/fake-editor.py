#!/usr/bin/env python3
"""Deterministic editor used by CLI contract cases."""
import os
import sys
from pathlib import Path

for name in sys.argv[1:]:
    path = Path(name)
    path.write_bytes(path.read_bytes() + b"edited\n")
