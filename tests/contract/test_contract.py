import os
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

from cases import Case
from run import compare_result, fixture_directory, run_case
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
        workspace = runner.WORKSPACE
        workspace.mkdir(parents=True, exist_ok=True)
        sentinel = workspace / "sentinel"
        sentinel.write_bytes(b"keep")
        try:
            with self.assertRaises(FileExistsError):
                run_case(self.root / "missing", self.case)
            self.assertEqual(sentinel.read_bytes(), b"keep")
        finally:
            import shutil
            if workspace.exists():
                shutil.rmtree(workspace)

    def test_server_constructor_failure_removes_created_workspace(self):
        import run as runner
        from unittest.mock import patch

        with patch.object(runner, "WebDAVServer", side_effect=RuntimeError("constructor failed")):
            with self.assertRaisesRegex(RuntimeError, "constructor failed"):
                run_case(self.root / "missing", self.case)
        self.assertFalse(runner.WORKSPACE.exists())

    def test_missing_fixture_has_explicit_error(self):
        (self.common / "stdout.txt").unlink()
        with self.assertRaisesRegex(AssertionError, "missing fixture.*stdout.txt"):
            compare_result(self.case, RunResult(0, b"hello\n", b"", b"", False), self.common)

    @unittest.skipUnless(
        sys.platform == "linux" and shutil.which("cc") is not None,
        "requires Linux and a C compiler",
    )
    def test_edit_temp_preload_fails_only_matching_create_calls(self):
        import os
        import subprocess

        helper = Path(__file__).parent / "helpers" / "fail-edit-temp-create.c"
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            library = root / "libfail-edit-temp-create.so"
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
                "  fd = open(argv[3], O_CREAT | O_EXCL | O_WRONLY, 0600);\n"
                "  if (fd == -1) return 3;\n"
                "  close(fd);\n"
                "  unlink(argv[3]);\n"
                "  return 0;\n"
                "}\n"
            )
            subprocess.run(
                [
                    "cc", "-Wall", "-Wextra", "-Werror", "-shared",
                    "-fPIC", "-o", str(library), str(helper), "-ldl",
                ],
                check=True,
                capture_output=True,
                text=True,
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
            environment = dict(os.environ, LD_PRELOAD=str(library))
            with tempfile.TemporaryDirectory(
                prefix="cadaver-edit-", dir="/tmp"
            ) as edit_dir:
                edit_root = Path(edit_dir)
                subprocess.run(
                    [
                        str(probe),
                        str(edit_root / "open-probe"),
                        str(edit_root / "openat-probe"),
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
        target = update_fixture_for_profile(profile_root, "no-readline", "sample", {
            "status.txt": b"0\n", "stdout.txt": b"no readline\n", "stderr.txt": b""})
        self.assertEqual(target, profile_root / "no-readline" / "sample")
        self.assertEqual((common / "stdout.txt").read_bytes(), b"readline\n")
        update_fixture_for_profile(profile_root, "readline", "sample", {
            "status.txt": b"0\n", "stdout.txt": b"readline\n", "stderr.txt": b""})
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

        contract_root = Path(__file__).resolve().parent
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
        self.assertEqual(home, runner.WORKSPACE / "home")
        self.assertEqual(work, runner.WORKSPACE / "work")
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
        update_fixture_for_profile(profile_root, "readline", "sample", actual)
        self.assertFalse(override.exists())


if __name__ == "__main__":
    unittest.main()
