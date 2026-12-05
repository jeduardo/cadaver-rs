import subprocess
import sys
from pathlib import Path
import unittest


ROOT = Path(__file__).resolve().parents[2]
CHECKER = ROOT / "scripts/check_pr_release_type.py"


class PullRequestTitlePolicyTests(unittest.TestCase):
    def check_title(self, title, changed_paths):
        self.assertTrue(CHECKER.is_file(), CHECKER)
        return subprocess.run(
            [sys.executable, str(CHECKER), title],
            input="\n".join(changed_paths),
            capture_output=True,
            check=False,
            text=True,
        )

    def test_rejects_release_title_for_ci_only_change(self):
        result = self.check_title(
            "fix(ci): repair the coverage workflow",
            [".github/workflows/ci.yml"],
        )

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("chore(ci)", result.stderr)

    def test_rejects_wrong_non_release_type_for_ci_configuration(self):
        result = self.check_title(
            "docs(ci): update the workflow",
            [".github/workflows/ci.yml"],
        )

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("chore(ci)", result.stderr)

    def test_rejects_release_title_for_non_source_change(self):
        result = self.check_title("fix: update build instructions", ["Makefile"])

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("src/", result.stderr)

    def test_rejects_case_insensitive_release_title_without_source_change(self):
        result = self.check_title("Fix: document a behavior", ["README.md"])

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("src/", result.stderr)

    def test_rejects_feature_title_without_source_change(self):
        result = self.check_title(
            "feature: add a capability", ["README.md"]
        )

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("src/", result.stderr)

    def test_rejects_revert_title_without_source_change(self):
        result = self.check_title(
            "revert: restore the old CI configuration", ["README.md"]
        )

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("src/", result.stderr)

    def test_rejects_breaking_title_without_source_change(self):
        result = self.check_title(
            "chore!: change the CI pipeline", [".github/workflows/ci.yml"]
        )

        self.assertNotEqual(result.returncode, 0)

    def test_accepts_chore_ci_title_for_ci_configuration(self):
        result = self.check_title(
            "chore(ci): gate patch coverage",
            [
                ".github/workflows/ci.yml",
                ".codecov.yml",
                "AGENTS.md",
            ],
        )

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_accepts_dependency_title_for_ci_action_updates(self):
        result = self.check_title(
            "build(deps): update GitHub Actions",
            [".github/workflows/ci.yml"],
        )

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_accepts_release_please_title_for_release_metadata(self):
        result = self.check_title(
            "chore(main): release cadaver-rs 0.3.0",
            ["CHANGELOG.md", "Cargo.toml", ".release-please-manifest.json"],
        )

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_accepts_dependency_title_for_dependency_changes(self):
        result = self.check_title(
            "build(deps): update a dependency",
            ["Cargo.toml", "Cargo.lock"],
        )

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_accepts_release_title_for_rust_source_change(self):
        result = self.check_title(
            "fix(session): handle a failed request",
            ["src/session.rs", ".github/workflows/ci.yml"],
        )

        self.assertEqual(result.returncode, 0, result.stderr)


if __name__ == "__main__":
    unittest.main()
