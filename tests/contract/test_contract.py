import os
import shutil
import subprocess
import sys
from dataclasses import replace
import tempfile
import unittest
from pathlib import Path

from cases import Case
from run import (
    compare_result, fixture_directory, readline_input_steps,
    readline_key_steps, run_case,
)
from harness import RunResult
from webdav_server import WebDAVServer


class ContractTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp())
        self.common = self.root / "common" / "sample"
        self.common.mkdir(parents=True)
        (self.common / "status.txt").write_bytes(b"0\n")
        (self.common / "stdout.txt").write_bytes(b"hello\n")
        (self.common / "stderr.txt").write_bytes(b"")
        self.case = Case("sample", (), b"", False, 2, 0, self.common)

    def tearDown(self):
        import shutil
        shutil.rmtree(self.root)

    def test_remote_glob_checks_matches_without_requiring_order(self):
        fixture = self.root / "common" / "remote-glob-interrupt"
        fixture.mkdir()
        (fixture / "status.txt").write_bytes(b"0\n")
        (fixture / "terminal.txt").write_bytes(
            b"matches: item-0001.txt item-0002.txt\n"
        )
        case = Case(
            "remote-glob-interrupt", (), b"", True, 2, 0, fixture
        )
        result = RunResult(
            0, b"", b"", b"matches: item-0002.txt item-0001.txt\n", False
        )

        compare_result(case, result, fixture)

    def test_remote_glob_rejects_different_match_contents(self):
        fixture = self.root / "common" / "remote-glob-interrupt-mismatch"
        fixture.mkdir()
        (fixture / "status.txt").write_bytes(b"0\n")
        (fixture / "terminal.txt").write_bytes(
            b"matches: item-0001.txt item-0002.txt\n"
        )
        case = Case(
            "remote-glob-interrupt", (), b"", True, 2, 0, fixture
        )
        result = RunResult(
            0, b"", b"", b"matches: item-0001.txt item-0003.txt\n", False
        )

        with self.assertRaisesRegex(AssertionError, "glob match contents differ"):
            compare_result(case, result, fixture)

    def test_exact_output_and_status_mismatches_fail(self):
        good = RunResult(0, b"hello\n", b"", b"", False)
        compare_result(self.case, good, self.common)
        with self.assertRaises(AssertionError):
            compare_result(self.case, RunResult(0, b"hello\r\n", b"", b"", False), self.common)
        with self.assertRaises(AssertionError):
            compare_result(self.case, RunResult(1, b"hello\n", b"", b"", False), self.common)

    def test_missing_get_destination_has_clear_outcome_error(self):
        from cases import transfer_missing_check
        with self.assertRaisesRegex(
            AssertionError,
            "missing remote GET did not create destination",
        ):
            transfer_missing_check(None, self.root)

    def test_terminal_normalization_precedes_fixture_comparison(self):
        from cases import Case
        fixture = self.root / "terminal-case"
        fixture.mkdir()
        (fixture / "status.txt").write_bytes(b"0\n")
        (fixture / "terminal.txt").write_bytes(
            b"path /tmp/cadaver-edit-XXXXXX.txt\n"
        )
        case = Case(
            "terminal", (), b"", True, 2, 0, fixture,
            terminal_normalizations=((
                rb"/tmp/cadaver-edit-[A-Za-z0-9]{6}",
                b"/tmp/cadaver-edit-XXXXXX",
            ),),
        )
        result = RunResult(
            0, b"", b"", b"path /tmp/cadaver-edit-a1b2c3.txt\n", False
        )
        compare_result(case, result, fixture)

    def test_terminal_normalizes_contract_root_paths(self):
        from unittest.mock import patch
        from run import CONTRACT_PATH_PREFIX

        fixture = self.root / "contract-path-case"
        fixture.mkdir()
        (fixture / "status.txt").write_bytes(b"0\n")
        expected_root = b"/old checkout/tests/contract"
        (fixture / "terminal.txt").write_bytes(
            b"set pager " + expected_root + b"/helpers/fake-pager.py\n"
            b"file://" + expected_root + b"/fixtures/client.p12\n"
        )
        contract_dir = self.root / "current checkout" / "tests" / "contract"
        actual_root = os.fsencode(contract_dir)
        case = Case("contract-path", (), b"", True, 2, 0, fixture)
        result = RunResult(
            0, b"", b"",
            b"set pager " + actual_root + b"/helpers/fake-pager.py\n"
            b"file://" + actual_root + b"/fixtures/client.p12\n",
            False,
        )

        with patch("run.CONTRACT_DIR", contract_dir):
            compare_result(case, result, fixture)

    def test_contract_path_alias_uses_configured_paths(self):
        contract_dir = self.root / "contract alias"
        path_prefix = self.root / "contract fixture alias"
        environment = os.environ.copy()
        environment.update({
            "CADAVER_CONTRACT_DIR": str(contract_dir),
            "CADAVER_CONTRACT_PATH_PREFIX": str(path_prefix),
            "PYTHONPATH": str(Path(__file__).resolve().parent),
        })
        result = subprocess.run(
            [
                sys.executable,
                "-c",
                "import run; print(run.CONTRACT_DIR); "
                "print(run.CONTRACT_PATH_PREFIX.decode())",
            ],
            capture_output=True,
            text=True,
            env=environment,
            check=True,
        )

        self.assertEqual(
            result.stdout,
            f"{contract_dir}\n{path_prefix}\n",
        )

    def test_rust_edit_temp_paths_normalize_to_the_c_fixture(self):
        fixture = self.root / "rust-edit-temp-case"
        fixture.mkdir()
        (fixture / "status.txt").write_bytes(b"0\n")
        (fixture / "terminal.txt").write_bytes(
            b"path /tmp/cadaver-edit-XXXXXX.txt\n"
        )
        case = Case("rust-edit-temp", (), b"", True, 2, 0, fixture)
        result = RunResult(
            0,
            b"",
            b"",
            b"path /var/folders/tmp/cadaver-rs-edit-a1b2c3.txt\n",
            False,
        )

        compare_result(case, result, fixture, implementation="rust")

    def test_transfer_progress_normalization_removes_timing_frames(self):
        from cases import Case
        fixture = self.root / "progress-case"
        fixture.mkdir()
        (fixture / "status.txt").write_bytes(b"0\n")
        (fixture / "terminal.txt").write_bytes(b" succeeded.\n")
        case = Case(
            "progress", (), b"", True, 2, 0, fixture,
            terminal_normalizations=((
                rb"\rProgress: \[[=> ]+\] +[0-9]+\.[0-9]% of [0-9]+ bytes",
                b"",
            ),),
        )
        result = RunResult(
            0, b"", b"", b"\rProgress: [====>] 100.0% of 15 bytes succeeded.\n",
            False,
        )
        compare_result(case, result, fixture)

    def test_profile_override_then_common_fallback(self):
        profile = self.root / "readline" / "sample"
        profile.mkdir(parents=True)
        (profile / "stdout.txt").write_bytes(b"override\n")
        self.assertEqual(fixture_directory(self.root, "readline", "sample"), profile)
        self.assertEqual(fixture_directory(self.root, "no-readline", "sample"), self.common)

    def test_c_input_overrides_are_limited_to_the_selected_profile(self):
        common_inputs = ((b"common prompt", b"common input\n"),)
        c_readline_inputs = ((b"C readline prompt", b"C readline input\n"),)
        c_no_readline_inputs = (
            (b"C no-readline prompt", b"C no-readline input\n"),
        )
        case = Case(
            "sample", (), b"", True, 2, 0, self.common,
            interactive_inputs=common_inputs,
            c_interactive_inputs={
                "readline": c_readline_inputs,
                "no-readline": c_no_readline_inputs,
            },
        )

        self.assertEqual(
            readline_input_steps(case, "no-readline", implementation="c"),
            c_no_readline_inputs,
        )
        self.assertEqual(
            readline_input_steps(case, "no-readline", implementation="rust"),
            common_inputs,
        )
        self.assertEqual(
            readline_input_steps(case, "readline", implementation="c"),
            readline_key_steps(c_readline_inputs),
        )

    def test_c_fixture_update_reuses_an_implementation_override(self):
        from unittest.mock import patch
        from run import update_fixture_for_target

        c_override = self.root / "c" / "no-readline" / "sample"
        c_override.mkdir(parents=True)
        (c_override / "status.txt").write_bytes(b"0\n")
        (c_override / "stdout.txt").write_bytes(b"old C output\n")
        (c_override / "stderr.txt").write_bytes(b"")
        actual = {
            "status.txt": b"0\n",
            "stdout.txt": b"new C output\n",
            "stderr.txt": b"",
        }

        with patch("run.sys.platform", "darwin"):
            destination = update_fixture_for_target(
                self.root, "c", "no-readline", "sample", actual
            )

        self.assertEqual(destination, c_override)
        self.assertEqual(
            {path.name: path.read_bytes() for path in c_override.iterdir()},
            actual,
        )
        self.assertEqual((self.common / "stdout.txt").read_bytes(), b"hello\n")

    def test_implementation_fixture_precedes_profile_then_common(self):
        profile = self.root / "readline" / "sample"
        profile.mkdir(parents=True)
        rust = self.root / "rust" / "readline" / "sample"
        rust.mkdir(parents=True)
        common_only = self.root / "common" / "common-only"
        common_only.mkdir()

        self.assertEqual(
            fixture_directory(
                self.root, "readline", "sample", implementation="rust"
            ),
            rust,
        )
        self.assertEqual(
            fixture_directory(
                self.root, "readline", "sample", implementation="c"
            ),
            profile,
        )
        self.assertEqual(
            fixture_directory(
                self.root, "no-readline", "common-only",
                implementation="rust",
            ),
            common_only,
        )

    def test_macos_fixture_precedes_profile_but_not_rust_override(self):
        from unittest.mock import patch

        profile = self.root / "readline" / "sample"
        profile.mkdir(parents=True)
        platform = self.root / "platform" / "macos" / "readline" / "sample"
        platform.mkdir(parents=True)
        rust = self.root / "rust" / "readline" / "sample"
        rust.mkdir(parents=True)
        rust_platform = (
            self.root / "rust" / "platform" / "macos" / "readline"
            / "sample"
        )

        with patch("run.sys.platform", "darwin"):
            self.assertEqual(
                fixture_directory(
                    self.root, "readline", "sample", implementation="c"
                ),
                platform,
            )
            self.assertEqual(
                fixture_directory(
                    self.root, "readline", "sample", implementation="rust"
                ),
                rust,
            )
            rust_platform.mkdir(parents=True)
            self.assertEqual(
                fixture_directory(
                    self.root, "readline", "sample", implementation="rust"
                ),
                rust_platform,
            )

    def test_linux_rust_fixture_precedes_rust_profile(self):
        from unittest.mock import patch

        rust_profile = self.root / "rust" / "readline" / "sample"
        rust_profile.mkdir(parents=True)
        linux_platform = (
            self.root / "rust" / "platform" / "linux" / "readline"
            / "sample"
        )
        linux_platform.mkdir(parents=True)

        with patch("run.sys.platform", "linux"):
            self.assertEqual(
                fixture_directory(
                    self.root, "readline", "sample", implementation="rust"
                ),
                linux_platform,
            )

    def test_linux_rust_fixture_update_is_platform_scoped(self):
        from unittest.mock import patch
        from run import update_fixture_for_target

        rust_profile = self.root / "rust" / "no-readline" / "sample"
        rust_profile.mkdir(parents=True)
        (rust_profile / "status.txt").write_bytes(b"0\n")
        (rust_profile / "stdout.txt").write_bytes(b"Rust profile\n")
        (rust_profile / "stderr.txt").write_bytes(b"")
        linux_output = {
            "status.txt": b"0\n",
            "stdout.txt": b"Rust Linux\n",
            "stderr.txt": b"",
        }
        platform = (
            self.root / "rust" / "platform" / "linux" / "no-readline"
            / "sample"
        )

        with patch("run.sys.platform", "linux"):
            destination = update_fixture_for_target(
                self.root, "rust", "no-readline", "sample", linux_output,
                platform_specific=True,
            )
            self.assertEqual(
                fixture_directory(
                    self.root, "no-readline", "sample", implementation="rust"
                ),
                platform,
            )

        self.assertEqual(destination, platform)
        self.assertEqual(
            (rust_profile / "stdout.txt").read_bytes(), b"Rust profile\n"
        )
        self.assertEqual(
            (self.common / "stdout.txt").read_bytes(), b"hello\n"
        )

    def test_macos_rust_fixture_update_is_platform_scoped(self):
        from inspect import signature
        from unittest.mock import patch
        from run import update_fixture_for_target

        rust_profile = self.root / "rust" / "no-readline" / "sample"
        rust_profile.mkdir(parents=True)
        (rust_profile / "status.txt").write_bytes(b"0\n")
        (rust_profile / "stdout.txt").write_bytes(b"Rust profile\n")
        (rust_profile / "stderr.txt").write_bytes(b"")
        macos_output = {
            "status.txt": b"0\n",
            "stdout.txt": b"Rust macOS\n",
            "stderr.txt": b"",
        }
        platform = (
            self.root / "rust" / "platform" / "macos" / "no-readline"
            / "sample"
        )

        self.assertIn("platform_specific", signature(update_fixture_for_target).parameters)
        with patch("run.sys.platform", "darwin"):
            destination = update_fixture_for_target(
                self.root, "rust", "no-readline", "sample", macos_output,
                platform_specific=True,
            )
            self.assertEqual(
                fixture_directory(
                    self.root, "no-readline", "sample", implementation="rust"
                ),
                platform,
            )

        self.assertEqual(destination, platform)
        self.assertEqual(
            (rust_profile / "stdout.txt").read_bytes(), b"Rust profile\n"
        )
        self.assertEqual(
            (self.common / "stdout.txt").read_bytes(), b"hello\n"
        )

    def test_macos_c_fixture_update_preserves_shared_fixture(self):
        from unittest.mock import patch
        from run import update_fixture_for_profile

        baseline = {
            path.name: path.read_bytes()
            for path in self.common.iterdir()
            if path.is_file()
        }
        macos_output = dict(baseline)
        macos_output["stdout.txt"] = b"macOS output\n"
        platform = self.root / "platform" / "macos" / "no-readline" / "sample"

        with patch("run.sys.platform", "darwin"):
            destination = update_fixture_for_profile(
                self.root, "no-readline", "sample", macos_output
            )
            self.assertEqual(destination, platform)
            self.assertEqual(
                {path.name: path.read_bytes() for path in self.common.iterdir()},
                baseline,
            )
            self.assertEqual(
                {path.name: path.read_bytes() for path in platform.iterdir()},
                macos_output,
            )

            destination = update_fixture_for_profile(
                self.root, "no-readline", "sample", baseline
            )

        self.assertEqual(destination, self.common)
        self.assertFalse(platform.exists())

    def test_edit_temp_failure_library_is_built_outside_contract_tree(self):
        from run import build_edit_temp_library

        library = build_edit_temp_library()

        self.assertTrue(library.is_file())
        self.assertFalse(
            library.resolve().is_relative_to(Path(__file__).parent.resolve())
        )

    def test_server_url_rewrite_preserves_localhost_host(self):
        from run import replace_server_url

        self.assertEqual(
            replace_server_url(
                "http://localhost:18080/path",
                "http://127.0.0.1:54321/",
            ),
            "http://localhost:54321/path",
        )

    def test_server_url_rewrite_preserves_requested_scheme(self):
        from run import normalize_server_url, replace_server_url

        fixture_url = b"https://127.0.0.1:18080/"
        dynamic_url = replace_server_url(
            fixture_url, "http://127.0.0.1:54321/"
        )

        self.assertEqual(dynamic_url, b"https://127.0.0.1:54321/")
        self.assertEqual(
            normalize_server_url(dynamic_url, "http://127.0.0.1:54321/"),
            fixture_url,
        )

    def test_run_case_normalizes_unique_workspace_paths(self):
        import run as runner
        from unittest.mock import patch

        fixture = self.root / "common" / "workspace-path"
        fixture.mkdir()
        (fixture / "status.txt").write_bytes(b"0\n")
        (fixture / "stdout.txt").write_bytes(
            f"{self.root}/workspace-root/work\n"
            f"{self.root}/workspace-root/home\n".encode()
        )
        (fixture / "stderr.txt").write_bytes(b"")
        case = Case("workspace-path", (), b"", False, 2, 0, fixture)
        binary = self.root / "child"
        binary.write_text(
            "#!/bin/sh\nprintf '%s\\n%s\\n' \"$PWD\" \"$HOME\"\n"
        )
        binary.chmod(0o755)
        workspace_base = self.root / "workspace-root"

        with patch.object(runner, "WORKSPACE", workspace_base):
            run_case(binary, case, self.root, "no-readline")

    def test_run_case_normalizes_localhost_output_url(self):
        import run as runner
        from unittest.mock import patch

        class FakeServer:
            url = "http://127.0.0.1:54321/"

            def start(self, **_arguments):
                pass

            def close(self):
                pass

        case = replace(
            self.case,
            id="localhost-case",
            arguments=("http://localhost:18080/",),
            use_pty=True,
        )
        captured = {}

        def capture_run_program(_binary, arguments, *_args, **_kwargs):
            captured["arguments"] = arguments
            return RunResult(
                0, b"", b"", b"connected http://localhost:54321/\n", False
            )

        def capture_comparison(_case, result, *_args, **_kwargs):
            captured["terminal"] = result.terminal

        with (
            patch.object(runner, "WORKSPACE", self.root / "workspace"),
            patch.object(runner, "WebDAVServer", return_value=FakeServer()),
            patch.object(runner, "run_program", capture_run_program),
            patch.object(
                runner, "compare_result", side_effect=capture_comparison
            ),
        ):
            runner.run_case(
                self.root / "cadaver", case, self.root, "readline", "rust"
            )

        self.assertEqual(
            captured["arguments"], ("http://localhost:54321/",)
        )
        self.assertEqual(
            captured["terminal"], b"connected http://localhost:18080/\n"
        )

    def test_input_prompt_pattern_matches_non_webdav_prompts(self):
        from run import PTY_PROMPT_PATTERN

        self.assertRegex(b"\ndav:/? ", PTY_PROMPT_PATTERN)

    def test_run_case_rewrites_urls_in_staged_interactive_inputs(self):
        import run as runner
        from unittest.mock import patch

        class FakeServer:
            url = "http://127.0.0.1:54321/"

            def start(self, **_arguments):
                pass

            def close(self):
                pass

        case = replace(
            self.case,
            id="interactive-url-case",
            use_pty=True,
            interactive_inputs=((
                b"dav:!> ",
                b"set client-cert /work/tests/contract/fixtures/tls/client.p12\n"
                b"open http://127.0.0.1:18080/\n",
            ),),
        )
        captured = {}

        def capture_run_program(*_args, **kwargs):
            captured["inputs"] = kwargs["interactive_inputs"]
            return RunResult(0, b"", b"", b"", False)

        with (
            patch.object(runner, "WORKSPACE", self.root / "workspace"),
            patch.object(runner, "WebDAVServer", return_value=FakeServer()),
            patch.object(runner, "run_program", capture_run_program),
            patch.object(runner, "compare_result"),
        ):
            runner.run_case(
                self.root / "cadaver", case, self.root, "no-readline", "rust"
            )

        self.assertEqual(
            captured["inputs"],
            ((
                b"dav:!> ",
                b"set client-cert "
                + os.fsencode(runner.CONTRACT_DIR)
                + b"/fixtures/tls/client.p12\n"
                b"open http://127.0.0.1:54321/\n",
            ),),
        )

    def test_run_case_rewrites_urls_before_readline_key_steps(self):
        import run as runner
        from unittest.mock import patch

        class FakeServer:
            url = "http://127.0.0.1:54321/"

            def start(self, **_arguments):
                pass

            def close(self):
                pass

        case = replace(
            self.case,
            id="readline-interactive-url-case",
            use_pty=True,
            readline_interactive_inputs=((
                b"dav:!> ",
                b"set client-cert /work/tests/contract/fixtures/tls/client.p12\n"
                b"open http://127.0.0.1:18080/\n",
            ),),
        )
        captured = {}

        def capture_run_program(*_args, **kwargs):
            captured["inputs"] = kwargs["interactive_inputs"]
            return RunResult(0, b"", b"", b"", False)

        with (
            patch.object(runner, "WORKSPACE", self.root / "workspace"),
            patch.object(runner, "WebDAVServer", return_value=FakeServer()),
            patch.object(runner, "run_program", capture_run_program),
            patch.object(runner, "compare_result"),
        ):
            runner.run_case(
                self.root / "cadaver", case, self.root, "readline", "rust"
            )

        typed_input = b"".join(value for _, value in captured["inputs"])
        self.assertIn(b"open http://127.0.0.1:54321/", typed_input)
        self.assertIn(
            b"set client-cert "
            + os.fsencode(runner.CONTRACT_DIR)
            + b"/fixtures/tls/client.p12",
            typed_input,
        )
        self.assertNotIn(b"open http://127.0.0.1:18080/", typed_input)

    def test_run_case_can_send_input_without_waiting_for_a_prompt(self):
        import run as runner
        from unittest.mock import patch

        class FakeServer:
            url = "http://127.0.0.1:54321/"

            def start(self, **_arguments):
                pass

            def close(self):
                pass

        case = replace(
            self.case,
            id="batch-input-case",
            input_bytes=b"open http://127.0.0.1:18080/\\nquit\\n",
            use_pty=True,
            prompt_gated_input=False,
        )
        captured = {}

        def capture_run_program(*_args, **kwargs):
            captured["input_prompt_pattern"] = kwargs["input_prompt_pattern"]
            return RunResult(0, b"", b"", b"", False)

        with (
            patch.object(runner, "WORKSPACE", self.root / "workspace"),
            patch.object(runner, "WebDAVServer", return_value=FakeServer()),
            patch.object(runner, "run_program", capture_run_program),
            patch.object(runner, "compare_result"),
        ):
            runner.run_case(
                self.root / "cadaver", case, self.root, "no-readline", "rust"
            )

        self.assertIsNone(captured["input_prompt_pattern"])

    def test_run_case_disables_lock_support_for_existing_cases(self):
        import run as runner
        from unittest.mock import patch

        class FakeServer:
            url = "http://127.0.0.1:54321/"
            _supports_locks = True

            def start(self, **_arguments):
                captured["supports_locks"] = self._supports_locks

            def close(self):
                pass

        captured = {}
        with (
            patch.object(runner, "WORKSPACE", self.root / "workspace"),
            patch.object(runner, "WebDAVServer", return_value=FakeServer()),
            patch.object(
                runner, "run_program",
                return_value=RunResult(0, b"", b"", b"", False),
            ),
            patch.object(runner, "compare_result"),
        ):
            runner.run_case(
                self.root / "cadaver", self.case, self.root, "no-readline",
                implementation="rust",
            )

        self.assertFalse(captured["supports_locks"])

    def test_run_case_gates_rust_readline_input_for_added_cases(self):
        import run as runner
        from unittest.mock import patch

        class FakeServer:
            url = "http://127.0.0.1:54321/"

            def start(self, **_arguments):
                pass

            def close(self):
                pass

        case = replace(
            self.case,
            id="readline-batch-input-case",
            input_bytes=b"quit\\n",
            use_pty=True,
            prompt_gated_input=False,
        )
        captured = {}

        def capture_run_program(*_args, **kwargs):
            captured["input_prompt_pattern"] = kwargs["input_prompt_pattern"]
            return RunResult(0, b"", b"", b"", False)

        with (
            patch.object(runner, "WORKSPACE", self.root / "workspace"),
            patch.object(runner, "WebDAVServer", return_value=FakeServer()),
            patch.object(runner, "run_program", capture_run_program),
            patch.object(runner, "compare_result"),
        ):
            runner.run_case(
                self.root / "cadaver", case, self.root, "readline",
                implementation="rust",
            )

        self.assertEqual(
            captured["input_prompt_pattern"], runner.PTY_PROMPT_PATTERN
        )

    def test_run_case_uses_tls_server_configuration_and_url(self):
        import run as runner
        from unittest.mock import patch

        class FakeServer:
            url = "https://127.0.0.1:54321/"

            def __init__(self):
                self.start_arguments = None

            def start(self, **arguments):
                self.start_arguments = arguments

            def close(self):
                pass

        certificate = self.root / "server.pem"
        key = self.root / "server.key"
        case = replace(
            self.case,
            id="tls-case",
            arguments=("https://127.0.0.1:18080/",),
            tls_certfile=certificate,
            tls_keyfile=key,
        )
        server = FakeServer()
        captured = {}

        def capture_run_program(_binary, arguments, *_args, **_kwargs):
            captured["arguments"] = arguments
            return RunResult(0, b"", b"", b"", False)

        with (
            patch.object(runner, "WORKSPACE", self.root / "workspace"),
            patch.object(runner, "WebDAVServer", return_value=server),
            patch.object(runner, "run_program", capture_run_program),
            patch.object(runner, "compare_result"),
        ):
            runner.run_case(
                self.root / "cadaver", case, self.root, "readline", "rust"
            )

        self.assertEqual(
            server.start_arguments,
            {"tls_certfile": certificate, "tls_keyfile": key},
        )
        self.assertEqual(captured["arguments"], ("https://127.0.0.1:54321/",))

    def test_run_case_rewrites_workspace_paths_in_environment(self):
        import run as runner
        from unittest.mock import patch

        class FakeServer:
            url = "http://127.0.0.1:54321/"

            def start(self, **_arguments):
                pass

            def close(self):
                pass

        workspace_base = self.root / "workspace-base"
        case = replace(
            self.case,
            environment={
                "PATH": f"{workspace_base}/work:/usr/bin:/bin",
            },
        )
        captured = {}

        def capture_run_program(_binary, _arguments, _input, cwd,
                                environment, *_args, **_kwargs):
            captured["cwd"] = cwd
            captured["path"] = environment["PATH"]
            return RunResult(0, b"hello\\n", b"", b"", False)

        with (
            patch.object(runner, "WORKSPACE", workspace_base),
            patch.object(runner, "WebDAVServer", return_value=FakeServer()),
            patch.object(runner, "run_program", capture_run_program),
            patch.object(runner, "compare_result"),
        ):
            runner.run_case(
                self.root / "cadaver", case, self.root, "readline", "rust"
            )

        self.assertEqual(
            captured["path"], f"{captured['cwd']}/work:/usr/bin:/bin"
        )

    def test_run_case_rewrites_edit_temp_preload_for_platform(self):
        import run as runner
        from unittest.mock import patch

        class FakeServer:
            url = "http://127.0.0.1:54321/"

            def start(self, **_arguments):
                pass

            def close(self):
                pass

        library = self.root / "libfail-edit-temp-create.so"
        case = replace(
            self.case,
            environment={
                "LD_PRELOAD": (
                    "/work/tests/helpers/libfail-edit-temp-create.so"
                ),
            },
        )
        captured = {}

        def capture_run_program(_binary, _arguments, _input, _cwd,
                                environment, *_args, **_kwargs):
            captured.update(environment)
            return RunResult(0, b"", b"", b"", False)

        with (
            patch.object(runner, "WORKSPACE", self.root / "workspace"),
            patch.object(runner, "WebDAVServer", return_value=FakeServer()),
            patch.object(
                runner, "build_edit_temp_library", return_value=library
            ),
            patch.object(runner, "run_program", capture_run_program),
            patch.object(runner, "compare_result"),
        ):
            runner.run_case(
                self.root / "cadaver", case, self.root, "readline", "rust"
            )

        if sys.platform == "darwin":
            self.assertEqual(captured["DYLD_INSERT_LIBRARIES"], str(library))
            self.assertEqual(captured["DYLD_FORCE_FLAT_NAMESPACE"], "1")
            self.assertNotIn("LD_PRELOAD", captured)
        else:
            self.assertEqual(captured["LD_PRELOAD"], str(library))

    def test_run_cases_continues_after_a_failed_case(self):
        from unittest.mock import patch
        from run import run_cases

        later = Case("later", (), b"", False, 2, 0, self.common)
        with patch(
            "run.run_case",
            side_effect=[AssertionError("mismatch"), None],
        ):
            outcomes = run_cases(
                self.root / "child",
                [self.case, later],
                self.root,
                "readline",
                "rust",
            )

        self.assertEqual(
            [(outcome.case_id, outcome.status) for outcome in outcomes],
            [("sample", "FAIL"), ("later", "PASS")],
        )

    def test_rust_fixture_update_keeps_shared_fixtures_unchanged(self):
        from run import update_fixture_for_target

        before = {
            path.name: path.read_bytes() for path in self.common.iterdir()
        }
        actual = {
            "status.txt": b"0\n",
            "stdout.txt": b"cadaver-rs\n",
            "stderr.txt": b"",
        }

        destination = update_fixture_for_target(
            self.root, "rust", "readline", "sample", actual
        )

        self.assertEqual(
            destination, self.root / "rust" / "readline" / "sample"
        )
        self.assertEqual(
            {path.name: path.read_bytes() for path in self.common.iterdir()},
            before,
        )
        self.assertEqual(
            fixture_directory(
                self.root, "readline", "sample", implementation="rust"
            ),
            destination,
        )

    def test_rust_fixture_update_removes_override_when_shared_matches(self):
        from run import update_fixture_for_target

        override = self.root / "rust" / "readline" / "sample"
        override.mkdir(parents=True)
        (override / "stale.txt").write_bytes(b"stale")
        actual = {
            path.name: path.read_bytes() for path in self.common.iterdir()
        }

        destination = update_fixture_for_target(
            self.root, "rust", "readline", "sample", actual
        )

        self.assertEqual(destination, self.common)
        self.assertFalse(override.exists())

    def test_outcome_callback_runs_and_default_does_not_rewrite(self):
        called = []
        case = Case("sample", (), b"", False, 2, 0, self.common,
                    outcome_checks=(lambda server, work: called.append((server, work)),))
        binary = self.root / "child"
        binary.write_text("#!/bin/sh\nprintf 'hello\\n'\n")
        binary.chmod(0o755)
        before = {p.name: p.read_bytes() for p in self.common.iterdir()}
        run_case(binary, case, self.root, "no-readline")
        self.assertEqual(len(called), 1)
        self.assertEqual({p.name: p.read_bytes() for p in self.common.iterdir()}, before)

    def test_case_fixture_dir_is_used_for_profile_selection(self):
        case_root = self.root / "case-fixtures"
        common = case_root / "common" / "sample"
        common.mkdir(parents=True)
        (common / "stdout.txt").write_bytes(b"hello\n")
        (common / "stderr.txt").write_bytes(b"")
        (common / "status.txt").write_bytes(b"0\n")
        profile = case_root / "readline" / "sample"
        profile.mkdir(parents=True)
        (profile / "stdout.txt").write_bytes(b"wrong profile\n")
        case = Case("sample", (), b"", False, 2, 0, common)
        binary = self.root / "child"
        binary.write_text("#!/bin/sh\nprintf 'hello\\n'\n")
        binary.chmod(0o755)
        run_case(binary, case, profile="no-readline")
        with self.assertRaises(AssertionError):
            run_case(binary, case, profile="readline")

    def test_timeout_and_status_mismatch_never_update_fixtures(self):
        for result in (RunResult(0, b"new\n", b"", b"", True),
                       RunResult(1, b"new\n", b"", b"", False)):
            before = {p.name: p.read_bytes() for p in self.common.iterdir()}
            with self.assertRaises(AssertionError):
                compare_result(self.case, result, self.common, update_fixtures=True)
            self.assertEqual({p.name: p.read_bytes() for p in self.common.iterdir()}, before)

    def test_preexisting_workspace_is_preserved(self):
        import run as runner
        from unittest.mock import patch
        workspace = self.root / "workspace"
        workspace.mkdir()
        sentinel = workspace / "sentinel"
        sentinel.write_bytes(b"keep")
        binary = self.root / "child"
        binary.write_text("#!/bin/sh\nprintf 'hello\\n'\n")
        binary.chmod(0o755)

        with patch.object(runner, "WORKSPACE", workspace):
            run_case(binary, self.case)

        self.assertEqual(sentinel.read_bytes(), b"keep")
        self.assertEqual(list(workspace.iterdir()), [sentinel])

    def test_server_constructor_failure_removes_created_workspace(self):
        import run as runner
        from unittest.mock import patch

        workspace_parent = self.root / "workspace-parent"
        workspace_parent.mkdir()
        workspace_base = workspace_parent / "contract"
        with (
            patch.object(runner, "WORKSPACE", workspace_base),
            patch.object(
                runner, "WebDAVServer",
                side_effect=RuntimeError("constructor failed"),
            ),
        ):
            with self.assertRaisesRegex(RuntimeError, "constructor failed"):
                run_case(self.root / "missing", self.case)
        self.assertEqual(list(workspace_parent.iterdir()), [])

    def test_missing_fixture_has_explicit_error(self):
        (self.common / "stdout.txt").unlink()
        with self.assertRaisesRegex(AssertionError, "missing fixture.*stdout.txt"):
            compare_result(self.case, RunResult(0, b"hello\n", b"", b"", False), self.common)

    @unittest.skipUnless(
        sys.platform in ("linux", "darwin") and shutil.which("cc") is not None,
        "requires macOS or Linux and a C compiler",
    )
    def test_edit_temp_preload_fails_only_matching_create_calls(self):
        import os
        import subprocess

        helper = Path(__file__).parent / "helpers" / "fail-edit-temp-create.c"
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            suffix = ".dylib" if sys.platform == "darwin" else ".so"
            library = root / ("libfail-edit-temp-create" + suffix)
            probe_source = root / "probe.c"
            probe = root / "probe"
            probe_source.write_text(
                "#include <errno.h>\n"
                "#include <fcntl.h>\n"
                "#include <unistd.h>\n"
                "int main(int argc, char **argv) {\n"
                "  int fd;\n"
                "  (void)argc;\n"
                "  errno = 0;\n"
                "  fd = open(argv[1], O_CREAT | O_EXCL | O_WRONLY, 0600);\n"
                "  if (fd != -1 || errno != EMFILE) return 1;\n"
                "  errno = 0;\n"
                "  fd = openat(AT_FDCWD, argv[2], "
                "O_CREAT | O_EXCL | O_WRONLY,\n"
                "              0600);\n"
                "  if (fd != -1 || errno != EMFILE) return 2;\n"
                "  errno = 0;\n"
                "  fd = open(argv[3], O_CREAT | O_EXCL | O_WRONLY, 0600);\n"
                "  if (fd != -1 || errno != EMFILE) return 3;\n"
                "  errno = 0;\n"
                "  fd = openat(AT_FDCWD, argv[4], "
                "O_CREAT | O_EXCL | O_WRONLY,\n"
                "              0600);\n"
                "  if (fd != -1 || errno != EMFILE) return 4;\n"
                "  fd = open(argv[5], O_CREAT | O_EXCL | O_WRONLY, 0600);\n"
                "  if (fd == -1) return 5;\n"
                "  close(fd);\n"
                "  unlink(argv[5]);\n"
                "  return 0;\n"
                "}\n"
            )
            helper_flags = (
                ["-dynamiclib"]
                if sys.platform == "darwin"
                else ["-shared", "-fPIC"]
            )
            warning_flags = ["-Wall", "-Wextra"]
            if sys.platform == "linux":
                warning_flags.append("-Werror")
            helper_command = [
                "cc", *warning_flags, *helper_flags, "-o", str(library),
                str(helper),
            ]
            if sys.platform == "linux":
                helper_command.append("-ldl")
            subprocess.run(
                helper_command, check=True, capture_output=True, text=True
            )
            subprocess.run(
                [
                    "cc", "-Wall", "-Wextra", "-Werror", "-o",
                    str(probe), str(probe_source),
                ],
                check=True,
                capture_output=True,
                text=True,
            )
            environment = dict(os.environ)
            if sys.platform == "darwin":
                environment["DYLD_INSERT_LIBRARIES"] = str(library)
                environment["DYLD_FORCE_FLAT_NAMESPACE"] = "1"
            else:
                environment["LD_PRELOAD"] = str(library)
            with (
                tempfile.TemporaryDirectory(
                    prefix="cadaver-edit-", dir="/tmp"
                ) as edit_dir,
                tempfile.TemporaryDirectory(
                    prefix="cadaver-rs-edit-", dir="/tmp"
                ) as rust_edit_dir,
            ):
                edit_root = Path(edit_dir)
                rust_edit_root = Path(rust_edit_dir)
                subprocess.run(
                    [
                        str(probe),
                        str(edit_root / "open-probe"),
                        str(edit_root / "openat-probe"),
                        str(rust_edit_root / "open-probe"),
                        str(rust_edit_root / "openat-probe"),
                        str(root / "ordinary-file"),
                    ],
                    check=True,
                    env=environment,
                    timeout=5,
                )

    def test_fixture_update_explicit(self):
        case = Case("sample", (), b"", False, 2, 0, self.common)
        result = RunResult(0, b"new\n", b"", b"", False)
        with self.assertRaises(AssertionError):
            compare_result(case, result, self.common)
        compare_result(case, result, self.common, update_fixtures=True)
        self.assertEqual((self.common / "stdout.txt").read_bytes(), b"new\n")

    def test_profile_update_promotes_difference_without_overwriting_common(self):
        from run import update_fixture_for_profile
        (self.common / "stdout.txt").write_bytes(b"readline\n")
        profile_root = self.root / "fixtures"
        common = profile_root / "common" / "sample"
        common.mkdir(parents=True)
        (common / "status.txt").write_bytes(b"0\n")
        (common / "stderr.txt").write_bytes(b"")
        (common / "stdout.txt").write_bytes(b"readline\n")
        from unittest.mock import patch
        with patch("run.sys.platform", "linux"):
            target = update_fixture_for_profile(
                profile_root, "no-readline", "sample", {
                    "status.txt": b"0\n",
                    "stdout.txt": b"no readline\n",
                    "stderr.txt": b"",
                }
            )
        self.assertEqual(target, profile_root / "no-readline" / "sample")
        self.assertEqual((common / "stdout.txt").read_bytes(), b"readline\n")
        with patch("run.sys.platform", "linux"):
            update_fixture_for_profile(profile_root, "readline", "sample", {
                "status.txt": b"0\n",
                "stdout.txt": b"readline\n",
                "stderr.txt": b"",
            })
        self.assertFalse((profile_root / "readline" / "sample").exists())

    def test_case_helper_paths_resolve_to_contract_root(self):
        from unittest.mock import patch
        import run as runner

        helper_path = "/work/tests/contract/helpers/fake-editor.py"
        case = Case(
            "helper-path", (),
            ("set editor " + helper_path + "\n").encode(),
            False, 2, 0, self.common,
            environment={"EDITOR": helper_path},
        )
        captured = {}

        def capture_run_program(binary, arguments, input_bytes, cwd, env,
                                use_pty, timeout_seconds, **kwargs):
            captured["input_bytes"] = input_bytes
            captured["environment"] = env
            return RunResult(0, b"", b"", b"", False)

        with patch.object(runner, "run_program", capture_run_program):
            with patch.object(runner, "compare_result"):
                run_case(self.root / "unused", case, self.root, "readline")

        contract_root = runner.CONTRACT_DIR
        expected = str(contract_root / "helpers" / "fake-editor.py")
        self.assertIn(os.fsencode(expected), captured["input_bytes"])
        self.assertEqual(captured["environment"]["EDITOR"], expected)

    def test_setup_receives_home_work_and_server_before_process_runs(self):
        from cases import Case
        import run as runner
        observed = []
        fixture = self.root / "common" / "setup-work"
        fixture.mkdir()
        for name, value in (("status.txt", b"0\n"), ("stdout.txt", b""),
                            ("stderr.txt", b"")):
            (fixture / name).write_bytes(value)

        def setup(home, work, server):
            (work / "created-before-process").write_text("ready")
            observed.append((home, work, server))

        case = Case("setup-work", (), b"", False, 2, 0, fixture, setup=setup)
        binary = self.root / "child"
        binary.write_text("#!/bin/sh\ntest -f created-before-process\n")
        binary.chmod(0o755)
        run_case(binary, case, self.root, "no-readline")
        self.assertEqual(len(observed), 1)
        home, work, server = observed[0]
        self.assertEqual(home, work.parent / "home")
        self.assertEqual(work, home.parent / "work")
        self.assertEqual(home.parent.parent, runner.WORKSPACE.parent)
        self.assertTrue(
            home.parent.name.startswith(runner.WORKSPACE.name + "-")
        )
        self.assertIsInstance(server, WebDAVServer)

    def test_outcome_callback_runs_when_updating_fixtures(self):
        called = []
        case = Case("sample", (), b"", False, 2, 0, self.common,
                    outcome_checks=(lambda server, work: called.append(
                        (server, work)),))
        binary = self.root / "child"
        binary.write_text("#!/bin/sh\nprintf 'hello\\n'\n")
        binary.chmod(0o755)
        run_case(binary, case, self.root, "no-readline", update_fixtures=True)
        self.assertEqual(len(called), 1)
        self.assertIsInstance(called[0][0], WebDAVServer)

    def test_case_rcfile_and_eof_setup_are_effective(self):
        from cases import CASES
        cases = {case.id: case for case in CASES}
        rc = cases["rcfile-controlled"]
        home = self.root / "home"
        home.mkdir()
        rc.setup(home, home, None)
        self.assertEqual((home / "test.rc").read_text(), "set tolerant\n")
        self.assertIn("set\n", rc.input_bytes.decode())
        self.assertEqual(cases["unreadable-rc"].arguments[1], "$HOME")
        self.assertIsNone(cases["missing-home"].environment["HOME"])
        eof = cases["eof"]
        self.assertTrue(eof.use_pty)
        self.assertEqual(eof.input_bytes, b"\x04")

    def test_local_commands_stay_in_the_controlled_work_directory(self):
        from cases import CASES
        case = next(case for case in CASES if case.id == "local-commands")
        self.assertEqual(case.input_bytes, b"lpwd\nlcd .\nlpwd\nlls .\nquit\n")

    def test_raw_mode_gate_is_used_only_for_c_readline(self):
        from unittest.mock import patch

        case = Case("sample", (), b"", True, 2, 0, self.common)
        (self.common / "terminal.txt").write_bytes(b"prompt")
        binary = self.root / "child"
        workspace = self.root / "workspace"
        results = (
            ("c", "readline", True),
            ("c", "no-readline", False),
            ("rust", "readline", False),
        )
        for implementation, profile, expected in results:
            with self.subTest(implementation=implementation, profile=profile):
                with patch("run.WORKSPACE", workspace), patch(
                    "run.run_program",
                    return_value=RunResult(0, b"", b"", b"prompt", False),
                ) as run_program:
                    run_case(
                        binary, case, self.root, profile,
                        implementation=implementation,
                    )

                self.assertEqual(
                    run_program.call_args.kwargs["wait_for_raw_mode"], expected
                )

    def test_successful_open_case_checks_connected_session(self):
        from cases import CASES
        case = next(case for case in CASES if case.id == "open-close-success")
        self.assertIn(b"\npwd\n", case.input_bytes)
        self.assertIsNotNone(case.setup)
        self.assertTrue(case.outcome_checks)

    def test_invalid_options_case_shows_searchdepth_fallback(self):
        from cases import CASES
        case = next(case for case in CASES if case.id == "invalid-options")
        commands = case.input_bytes.decode().splitlines()
        self.assertIn("set searchdepth 1", commands)
        valid_index = commands.index("set searchdepth 1")
        first_listing = commands.index("set")
        invalid_index = commands.index("set searchdepth 2")
        second_listing = commands.index("set", first_listing + 1)
        self.assertLess(valid_index, first_listing)
        self.assertLess(first_listing, invalid_index)
        self.assertLess(invalid_index, second_listing)

    def test_set_options_uses_valid_boolean_syntax(self):
        from cases import CASES
        case = next(case for case in CASES if case.id == "set-options")
        commands = case.input_bytes.decode().splitlines()
        for command in (
                "set tolerant", "unset overwrite", "set expect100", "unset utf8",
                "set quiet", "set searchall", "unset keepalive", "unset systemproxy"):
            self.assertIn(command, commands)
        self.assertNotIn("set tolerant on", commands)
        self.assertNotIn("set overwrite off", commands)

    def test_profile_update_matching_common_removes_stale_override(self):
        from unittest.mock import patch
        from run import update_fixture_for_profile
        profile_root = self.root / "fixtures"
        common = profile_root / "common" / "sample"
        common.mkdir(parents=True)
        override = profile_root / "readline" / "sample"
        override.mkdir(parents=True)
        (override / "stdout.txt").write_bytes(b"stale")
        actual = {"status.txt": b"0\n", "stdout.txt": b"common\n", "stderr.txt": b""}
        (common / "status.txt").write_bytes(actual["status.txt"])
        (common / "stdout.txt").write_bytes(actual["stdout.txt"])
        (common / "stderr.txt").write_bytes(actual["stderr.txt"])
        with patch("run.sys.platform", "linux"):
            update_fixture_for_profile(
                profile_root, "readline", "sample", actual
            )
        self.assertFalse(override.exists())


if __name__ == "__main__":
    unittest.main()
