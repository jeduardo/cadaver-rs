import json
from pathlib import Path
import subprocess
import tomllib
import unittest


ROOT = Path(__file__).resolve().parents[2]


class ReleaseConfigTests(unittest.TestCase):
    def test_manifest_version_matches_cargo_package_version(self):
        config_path = ROOT / ".release-please-config.json"
        manifest_path = ROOT / ".release-please-manifest.json"
        self.assertTrue(config_path.is_file(), config_path)
        self.assertTrue(manifest_path.is_file(), manifest_path)

        config = json.loads(config_path.read_text())
        manifest = json.loads(manifest_path.read_text())
        cargo = tomllib.loads((ROOT / "Cargo.toml").read_text())
        self.assertEqual(set(config["packages"]), {"."})
        self.assertEqual(config["packages"]["."]["release-type"], "rust")
        self.assertIs(config["draft"], True)
        self.assertEqual(
            config["bootstrap-sha"],
            "21011284900259dc519862d48d16e8440cba7453",
        )
        self.assertEqual(
            manifest,
            {".": cargo["package"]["version"]},
        )

    def test_coverage_job_runs_on_both_supported_platforms(self):
        workflow_path = ROOT / ".github/workflows/ci.yml"
        workflow = workflow_path.read_text()
        coverage_job = workflow.split("\n  coverage:\n", 1)[1].split(
            "\n  release-please:\n", 1
        )[0]

        self.assertIn(
            "          - os: ubuntu-latest\n            contract_dir: /work/tests/contract",
            coverage_job,
        )
        self.assertIn(
            "          - os: macos-latest\n            contract_dir: /tmp/cadaver-rs-contract/contract",
            coverage_job,
        )
        self.assertIn("runs-on: ${{ matrix.os }}", coverage_job)
        self.assertIn(
            "CADAVER_CONTRACT_DIR: ${{ matrix.contract_dir }}", coverage_job
        )
        self.assertIn('if [ "$RUNNER_OS" = "Linux" ]; then', coverage_job)
        self.assertIn("flags: ${{ matrix.os }}", coverage_job)
        self.assertIn(
            "directory: ${{ runner.temp }}/cadaver-rs-contract/coverage/merged",
            coverage_job,
        )
        self.assertIn("readline/lcov.info", coverage_job)
        self.assertIn("no-readline/lcov.info", coverage_job)

    def test_release_build_does_not_include_openssl(self):
        metadata = subprocess.run(
            ["cargo", "metadata", "--format-version", "1", "--no-deps"],
            cwd=ROOT,
            check=True,
            capture_output=True,
            text=True,
        )
        package = next(
            package
            for package in json.loads(metadata.stdout)["packages"]
            if package["name"] == "cadaver-rs"
        )
        normal_dependencies = {
            dependency["name"]
            for dependency in package["dependencies"]
            if dependency["kind"] in (None, "normal")
        }

        self.assertNotIn("openssl", normal_dependencies)
        self.assertNotIn("vendored-openssl", package["features"])

        dependency_tree = subprocess.run(
            [
                "cargo",
                "tree",
                "--locked",
                "--edges",
                "normal",
                "--target",
                "all",
                "--all-features",
                "--prefix",
                "none",
                "--format",
                "{p}",
            ],
            cwd=ROOT,
            check=True,
            capture_output=True,
            text=True,
        )
        normal_dependency_packages = {
            line.split(maxsplit=1)[0]
            for line in dependency_tree.stdout.splitlines()
            if line.strip()
        }
        for package_name in ("openssl", "openssl-sys", "openssl-src"):
            self.assertNotIn(package_name, normal_dependency_packages)


class DependabotAutoMergeConfigTests(unittest.TestCase):
    def test_dependabot_auto_merge_uses_app_token(self):
        workflow_path = ROOT / ".github/workflows/dependabot-auto-merge.yml"
        self.assertTrue(workflow_path.is_file(), workflow_path)
        workflow = workflow_path.read_text()

        for activity in ("opened", "reopened", "synchronize"):
            self.assertIn(f"      - {activity}", workflow)
        self.assertIn("pull_request_target:", workflow)
        self.assertIn(
            "github.event.pull_request.user.login == 'dependabot[bot]'",
            workflow,
        )
        self.assertIn("dependabot/fetch-metadata@v3", workflow)
        self.assertIn("version-update:semver-patch", workflow)
        self.assertIn("version-update:semver-minor", workflow)
        self.assertIn("actions/create-github-app-token@v2", workflow)
        self.assertIn("secrets.DEPENDABOT_APP_ID", workflow)
        self.assertIn("secrets.DEPENDABOT_APP_PRIVATE_KEY", workflow)
        self.assertIn("permission-contents: write", workflow)
        self.assertIn("permission-pull-requests: write", workflow)
        self.assertIn("gh pr merge --auto --squash", workflow)
        self.assertNotIn("actions/checkout", workflow)


if __name__ == "__main__":
    unittest.main()
