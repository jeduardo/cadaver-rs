"""Helpers for stopping subprocess groups."""
import os
import signal
import subprocess


def terminate_process_group(process):
    """Terminate a subprocess group and return its exit status."""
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
