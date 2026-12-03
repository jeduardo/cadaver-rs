from pathlib import Path
import subprocess
import unittest


ROOT = Path(__file__).resolve().parents[2]


class CICachingTests(unittest.TestCase):
    def run_make_dry_run(self, *arguments):
        return subprocess.run(
            ["make", "--no-print-directory", "-n", *arguments],
            cwd=ROOT,
            check=True,
            capture_output=True,
            text=True,
        ).stdout

    def test_rust_build_targets_use_workspace_target_root(self):
        output = self.run_make_dry_run(
            "RUST_TARGET_DIR=/workspace/target/ci",
            "CONTRACT_OUTPUT_DIR=/tmp/run-output",
            "test",
            "test-contract",
        )

        for target in (
            "/workspace/target/ci/test/rust/readline",
            "/workspace/target/ci/test/rust/no-readline",
            "/workspace/target/ci/contract/readline",
            "/workspace/target/ci/contract/no-readline",
        ):
            self.assertIn(target, output)
        self.assertIn('--output-dir "/tmp/run-output"', output)

    def test_make_test_full_passes_rust_target_dir(self):
        output = self.run_make_dry_run(
            "RUST_TARGET_DIR=/workspace/target/ci",
            "test-full",
        )

        self.assertIn(
            '--rust-target-dir "/workspace/target/ci"', output
        )

    def test_coverage_profiles_and_reports_stay_in_run_output_dirs(self):
        output = self.run_make_dry_run(
            "RUST_TARGET_DIR=/workspace/target/ci",
            "CONTRACT_OUTPUT_DIR=/tmp/run-output",
            "COVERAGE_DIR=/tmp/coverage-output",
            "COVERAGE=1",
            "test",
            "test-contract",
        )

        self.assertIn(
            "/workspace/target/ci/coverage/unit/readline", output
        )
        self.assertIn(
            "/workspace/target/ci/coverage/unit/no-readline", output
        )
        self.assertIn(
            'LLVM_PROFILE_FILE="/tmp/coverage-output/contract/readline/raw/',
            output,
        )
        self.assertIn(
            'raw_profile="/tmp/coverage-output/contract/no-readline/raw/',
            output,
        )
        self.assertIn(
            '"/tmp/run-output/logs/rust-readline-coverage.log"', output
        )
        self.assertIn(
            '"/tmp/coverage-output/contract/readline/report"', output
        )

    def test_ci_caches_rust_in_both_build_jobs(self):
        workflow = (ROOT / ".github/workflows/ci.yml").read_text()
        jobs = workflow.split("\njobs:\n", 1)[1]
        test_job, remaining_jobs = jobs.split("\n  coverage:\n", 1)
        coverage_job = remaining_jobs.split("\n  release-please:\n", 1)[0]

        for job in (test_job, coverage_job):
            rust_setup = job.index("- name: Set up Rust")
            rust_cache = job.index("uses: Swatinem/rust-cache@v2")
            self.assertGreater(rust_cache, rust_setup)
            self.assertIn(
                "RUST_TARGET_DIR: ${{ github.workspace }}/target/ci", job
            )

        self.assertIn(
            "CONTRACT_OUTPUT_DIR: ${{ runner.temp }}/cadaver-rs-contract",
            coverage_job,
        )
        self.assertIn("test_ci_caching.py", test_job)


if __name__ == "__main__":
    unittest.main()
