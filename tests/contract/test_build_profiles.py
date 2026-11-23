import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest

import build_profiles


ROOT = pathlib.Path(__file__).resolve().parents[2]


class BuildProfilesTest(unittest.TestCase):
    def test_prepare_source_patches_a_copy_before_running_autogen(self):
        with tempfile.TemporaryDirectory() as temporary_directory:
            root = pathlib.Path(temporary_directory)
            source_root = root / "c-source"
            (source_root / "m4").mkdir(parents=True)
            (source_root / "neon/macros").mkdir(parents=True)
            shutil.copyfile(
                ROOT / "upstream/cadaver/m4/readline.m4",
                source_root / "m4/readline.m4",
            )
            (source_root / ".git").mkdir()
            (source_root / ".git/marker").write_text("marker")
            autogen = source_root / "autogen.sh"
            autogen.write_text("#!/bin/sh\nprintf generated > configure\n")
            autogen.chmod(0o755)
            output_dir = root / "profiles"

            prepared = build_profiles.prepare_source(
                output_dir, source_root, build_profiles.run
            )

            self.assertEqual(prepared, output_dir / "source")
            self.assertTrue((prepared / "configure").is_file())
            self.assertFalse((prepared / ".git").exists())
            patched_macro = (prepared / "m4/readline.m4").read_text()
            self.assertIn("cad_have_readline_lib=yes", patched_macro)
            self.assertNotEqual(
                (prepared / "m4/readline.m4").read_bytes(),
                (source_root / "m4/readline.m4").read_bytes(),
            )
            self.assertFalse((source_root / "configure").exists())

    def test_build_command_timeout_terminates_child(self):
        with tempfile.TemporaryDirectory() as temporary_directory:
            command = [
                sys.executable, "-c", "import time; time.sleep(30)",
            ]
            with self.assertRaises(subprocess.TimeoutExpired):
                build_profiles.run(
                    command, pathlib.Path(temporary_directory),
                    timeout_seconds=0.1,
                )

    def test_builds_c_submodule_readline_and_fallback_profiles(self):
        c_source = ROOT / "upstream" / "cadaver"
        self.assertTrue((c_source / "autogen.sh").is_file())
        readline_macro = (c_source / "m4/readline.m4").read_bytes()

        with tempfile.TemporaryDirectory() as temporary_directory:
            output_dir = pathlib.Path(temporary_directory) / "profiles"
            command = [
                "python3",
                str(ROOT / "tests/contract/build_profiles.py"),
                "--output-dir",
                str(output_dir),
            ]
            result = subprocess.run(
                command,
                cwd=ROOT,
                check=True,
                capture_output=True,
                text=True,
            )

            source_copy = output_dir / "source"
            self.assertTrue((source_copy / "configure").is_file())
            self.assertNotEqual(
                (source_copy / "m4/readline.m4").read_bytes(), readline_macro
            )
            self.assertEqual(
                (c_source / "m4/readline.m4").read_bytes(), readline_macro
            )
            readline_config = (output_dir / "readline/config.h").read_text()
            fallback_config = (output_dir / "no-readline/config.h").read_text()
            self.assertRegex(
                readline_config, r"(?m)^#define HAVE_LIBREADLINE 1$"
            )
            self.assertNotRegex(
                fallback_config, r"(?m)^#define HAVE_LIBREADLINE 1$"
            )
            self.assertTrue((output_dir / "readline/cadaver").is_file())
            self.assertTrue((output_dir / "no-readline/cadaver").is_file())
            self.assertIn(str(output_dir / "readline/cadaver"), result.stdout)
            self.assertIn(
                str(output_dir / "no-readline/cadaver"), result.stdout
            )


if __name__ == "__main__":
    unittest.main()
