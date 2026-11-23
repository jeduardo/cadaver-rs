import subprocess
import tempfile
import time
import unittest
from pathlib import Path
from unittest.mock import patch

import run_matrix


class RunMatrixTests(unittest.TestCase):
    def test_runner_timeout_kills_process_group(self):
        with tempfile.TemporaryDirectory() as temporary_directory:
            root = Path(temporary_directory)
            ready_file = root / "descendant-ready"
            marker = root / "descendant-marker"
            runner = root / "slow-runner.py"
            descendant = (
                "import pathlib,signal,time; "
                f"pathlib.Path({str(ready_file)!r}).write_text('ready'); "
                "signal.signal(signal.SIGTERM, signal.SIG_IGN); "
                "time.sleep(.7); "
                f"pathlib.Path({str(marker)!r}).write_text('late')"
            )
            runner.write_text(chr(10).join((
                "import pathlib,subprocess,sys,time",
                f"subprocess.Popen([sys.executable, '-c', {descendant!r}])",
                f"ready=pathlib.Path({str(ready_file)!r})",
                "deadline=time.monotonic()+2",
                "while not ready.exists() and time.monotonic()<deadline:",
                "    time.sleep(.01)",
                "time.sleep(30)",
            )))

            with patch.object(run_matrix, "CONTRACT_RUNNER", runner):
                with self.assertRaises(subprocess.TimeoutExpired):
                    run_matrix.run_target(
                        "rust", "readline", root / "cadaver-rs", root,
                        timeout_seconds=0.3,
                    )

            time.sleep(1)
            self.assertFalse(marker.exists())


if __name__ == "__main__":
    unittest.main()
