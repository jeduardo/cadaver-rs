"""Helpers for stopping subprocess groups."""
import os
import signal
import subprocess


def signal_process_group(process, signal_number):
    try:
        os.killpg(process.pid, signal_number)
    except ProcessLookupError:
        pass
    except PermissionError:
        if process.poll() is None:
            process.send_signal(signal_number)


def terminate_process_group(process):
    """Send termination signals and return the status when available."""
    signal_process_group(process, signal.SIGTERM)
    try:
        code = process.wait(timeout=0.25)
    except subprocess.TimeoutExpired:
        code = None
    signal_process_group(process, signal.SIGKILL)
    if code is not None:
        return code
    try:
        return process.wait(timeout=0.25)
    except subprocess.TimeoutExpired:
        return process.poll()
