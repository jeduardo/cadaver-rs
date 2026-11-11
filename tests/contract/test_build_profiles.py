import pathlib
import subprocess
import tempfile
import unittest


ROOT = pathlib.Path(__file__).resolve().parents[2]


class BuildProfilesTest(unittest.TestCase):
    def test_builds_readline_and_fallback_profiles(self):
        with tempfile.TemporaryDirectory() as temporary_directory:
            output_dir = pathlib.Path(temporary_directory) / "profiles"
            result = subprocess.run(
                ["python3", str(ROOT / "tests/contract/build_profiles.py"),
                 "--output-dir", str(output_dir)],
                cwd=ROOT,
                check=True,
                capture_output=True,
                text=True,
            )

            readline_config = (output_dir / "readline/config.h").read_text()
            fallback_config = (output_dir / "no-readline/config.h").read_text()
            self.assertRegex(readline_config, r"(?m)^#define HAVE_LIBREADLINE 1$")
            self.assertNotRegex(fallback_config, r"(?m)^#define HAVE_LIBREADLINE 1$")
            self.assertTrue((output_dir / "readline/cadaver").is_file())
            self.assertTrue((output_dir / "no-readline/cadaver").is_file())
            self.assertIn(str(output_dir / "readline/cadaver"), result.stdout)
            self.assertIn(str(output_dir / "no-readline/cadaver"), result.stdout)


if __name__ == "__main__":
    unittest.main()
