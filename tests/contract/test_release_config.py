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
        self.assertIs(config.get("force-tag-creation"), True)
        self.assertEqual(
            config["bootstrap-sha"],
            "21011284900259dc519862d48d16e8440cba7453",
        )
        self.assertEqual(
            manifest,
            {".": cargo["package"]["version"]},
        )

    def test_codecov_gates_patch_and_project_coverage(self):
        config_path = ROOT / ".codecov.yml"
        self.assertTrue(config_path.is_file(), config_path)
        config = config_path.read_text()
        project_status = config.split("    project:\n", 1)[1].split(
            "    patch:\n", 1
        )[0]
        patch_status = config.split("    patch:\n", 1)[1]

        self.assertIn("target: auto", project_status)
        self.assertIn("threshold: 0%", project_status)
        self.assertIn("if_not_found: failure", project_status)
        self.assertIn("target: 80%", patch_status)
        self.assertIn("threshold: 0%", patch_status)
        self.assertIn("if_not_found: failure", patch_status)

    def test_pr_title_check_runs_in_required_test_job(self):
        workflow = (ROOT / ".github/workflows/ci.yml").read_text()
        test_job = workflow.split("\n  test:\n", 1)[1].split(
            "\n  coverage:\n", 1
        )[0]

        self.assertIn("pull-requests: read", workflow)
        self.assertIn("Validate PR release classification", test_job)
        self.assertIn("gh api --paginate", test_job)
        self.assertIn("scripts/check_pr_release_type.py", test_job)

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

    def test_release_archive_name_uses_the_tag_once(self):
        workflow = (ROOT / ".github/workflows/ci.yml").read_text()

        self.assertIn(
            'archive="${TAG_NAME}-${BUILD_TARGET}.tar.gz"', workflow
        )
        self.assertNotIn(
            'archive="cadaver-rs-${TAG_NAME}-${BUILD_TARGET}.tar.gz"',
            workflow,
        )

    def test_existing_release_can_be_rebuilt_by_tag(self):
        workflow = (ROOT / ".github/workflows/ci.yml").read_text()
        triggers = workflow.split("\njobs:\n", 1)[0]

        self.assertIn("workflow_dispatch:", triggers)
        self.assertIn("release_tag:", triggers)
        self.assertIn("required: true", triggers)
        release_please = workflow.split(
            "\n  release-please:\n", 1
        )[1].split("\n  release-build:\n", 1)[0]
        release_build = workflow.split(
            "\n  release-build:\n", 1
        )[1].split("\n  release-publish:\n", 1)[0]
        release_publish = workflow.split("\n  release-publish:\n", 1)[1]
        for job in (release_please, release_build, release_publish):
            self.assertIn("github.event_name == 'workflow_dispatch'", job)
        self.assertIn(
            "ref: ${{ inputs.release_tag || github.ref }}", workflow
        )
        self.assertIn(
            "${{ inputs.release_tag || "
            "needs.release-please.outputs.tag_name }}",
            workflow,
        )
        cleanup = release_publish.split(
            "\n      - name: Remove duplicated-prefix release archives\n",
            1,
        )[1].split("\n      - name: Upload release assets\n", 1)[0]
        self.assertIn("if: github.event_name == 'workflow_dispatch'", cleanup)
        self.assertIn("cadaver-rs-cadaver-rs-*.tar.gz", cleanup)
        self.assertIn(
            'gh release view "$TAG_NAME" --repo "$GITHUB_REPOSITORY"',
            cleanup,
        )
        self.assertIn("--json assets --jq", cleanup)
        self.assertIn("gh release delete-asset", cleanup)
        self.assertIn("gh release upload", release_publish)
        self.assertIn("--clobber", release_publish)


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
