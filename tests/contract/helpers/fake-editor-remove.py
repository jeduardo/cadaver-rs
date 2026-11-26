#!/usr/bin/env python3
"""Remove the temporary file supplied to the editor."""
import os
import sys

os.unlink(sys.argv[1])
