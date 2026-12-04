#!/usr/bin/env python3
"""Execute black-box CLI contract cases against a supplied binary."""
import argparse
import atexit
from collections import Counter
from dataclasses import dataclass
import os
import re
from pathlib import Path
import shlex
import shutil
import subprocess
import sys
import tempfile

from cases import CASES
from harness import CADAVER_PROMPT_MARKER, run_program
from webdav_server import WebDAVServer

WORKSPACE = Path("/tmp/cadaver-contract")
CONTRACT_DIR = Path(
    os.environ.get("CADAVER_CONTRACT_DIR")
    or Path(__file__).resolve().parent
)
FIXTURES = CONTRACT_DIR / "fixtures"
FIXTURE_SERVER_URL = b"http://127.0.0.1:18080/"
TLS_FIXTURE_SERVER_URL = b"https://127.0.0.1:18080/"
CONTRACT_PATH_INPUT_PREFIX = b"/work/tests/contract"
CONTRACT_PATH_PREFIX = os.fsencode(
    os.environ.get("CADAVER_CONTRACT_PATH_PREFIX", "/work/tests/contract")
)
PTY_PROMPT_PATTERN = rb"dav:[^\r\n]*(?:> |\? )"
_EDIT_TEMP_LIBRARY = None


def build_edit_temp_library():
    global _EDIT_TEMP_LIBRARY
    if _EDIT_TEMP_LIBRARY is not None and _EDIT_TEMP_LIBRARY.is_file():
        return _EDIT_TEMP_LIBRARY
    if sys.platform not in ("darwin", "linux"):
        raise RuntimeError("edit-temp failure injection needs macOS or Linux")

    source = CONTRACT_DIR / "helpers" / "fail-edit-temp-create.c"
    compiler = shlex.split(os.environ.get("CC", "cc"))
    if not compiler:
        raise RuntimeError("C compiler command is empty")
    output_dir = Path(tempfile.mkdtemp(prefix="cadaver-contract-helper-"))
    suffix = ".dylib" if sys.platform == "darwin" else ".so"
    library = output_dir / ("libfail-edit-temp-create" + suffix)
    flags = ["-dynamiclib"] if sys.platform == "darwin" else [
        "-shared", "-fPIC",
    ]
    command = [*compiler, *flags, str(source), "-o", str(library)]
    if sys.platform == "linux":
        command.append("-ldl")
    try:
        subprocess.run(
            command, check=True, capture_output=True, text=True
        )
    except (OSError, subprocess.CalledProcessError) as error:
        shutil.rmtree(output_dir, ignore_errors=True)
        detail = getattr(error, "stderr", None) or str(error)
        raise RuntimeError(
            "could not build edit-temp failure helper: " + detail
        ) from error
    atexit.register(shutil.rmtree, output_dir, ignore_errors=True)
    _EDIT_TEMP_LIBRARY = library
    return library


def readline_key_steps(input_steps, preserve_external_prompts=False):
    steps = []
    for step_index, (marker, input_bytes) in enumerate(input_steps):
        previous_marker = input_steps[step_index - 1][0] if step_index else None
        after_password = (
            previous_marker is not None
            and b"password" in previous_marker.lower()
        )
        if (
            step_index and marker and marker.startswith(b"dav:")
            and not after_password
        ):
            marker = CADAVER_PROMPT_MARKER
        if marker and (
            b"password" in marker.lower()
            or preserve_external_prompts
            and not marker.startswith(b"dav:")
            and b"username" not in marker.lower()
        ):
            steps.append((marker, input_bytes))
            continue
        try:
            lines = input_bytes.decode("utf-8").splitlines(keepends=True)
        except UnicodeDecodeError:
            steps.append((marker, input_bytes))
            continue
        for line in lines:
            has_ending = line.endswith(("\n", "\r"))
            command = line.rstrip("\r\n")
            previous_key = marker
            for character in command:
                key = character.encode("utf-8")
                steps.append((previous_key, key))
                previous_key = key if character.isprintable() else None
            if has_ending:
                steps.append((previous_key, b"\r"))
            marker = CADAVER_PROMPT_MARKER
    return tuple(steps)


def replace_contract_path(value):
    if isinstance(value, bytes):
        return value.replace(
            CONTRACT_PATH_INPUT_PREFIX, os.fsencode(CONTRACT_DIR)
        )
    return value.replace(
        CONTRACT_PATH_INPUT_PREFIX.decode(), str(CONTRACT_DIR)
    )


def normalize_contract_paths(value):
    value = value.replace(os.fsencode(CONTRACT_DIR), CONTRACT_PATH_PREFIX)
    patterns = (
        rb"(?<=\s)/[^\r\n]*?/tests/contract(?=/|\s|$)",
        rb"(?<=file://)/[^\r\n]*?/tests/contract(?=/|\s|$)",
    )
    for pattern in patterns:
        value = re.sub(pattern, CONTRACT_PATH_PREFIX, value)
    return value


def normalize_rust_package_version(value):
    pattern = (
        rb"cadaver-rs [0-9]+\.[0-9]+\.[0-9]+"
        rb"(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?"
    )
    return re.sub(pattern, b"cadaver-rs <version>", value)


def replace_workspace_path(value, workspace):
    if isinstance(value, bytes):
        return value.replace(
            os.fsencode(WORKSPACE), os.fsencode(workspace)
        )
    return value.replace(str(WORKSPACE), str(workspace))


def rewrite_interactive_inputs(input_steps, server_url):
    return tuple(
        (
            replace_server_url(
                replace_contract_path(marker), server_url
            ) if marker is not None else None,
            replace_server_url(
                replace_contract_path(input_bytes), server_url
            ),
        )
        for marker, input_bytes in input_steps
    )


def readline_input_steps(case, profile, server_url=None,
                         preserve_external_prompts=False,
                         implementation="rust"):
    has_c_override = (
        implementation == "c" and profile in case.c_interactive_inputs
    )
    input_steps = (
        case.c_interactive_inputs[profile]
        if has_c_override else case.interactive_inputs
    )

    def rewrite(input_steps):
        if server_url is None:
            return input_steps
        return rewrite_interactive_inputs(input_steps, server_url)

    if profile != "readline" or not case.use_pty:
        return rewrite(input_steps)
    if case.readline_interrupt_input:
        inputs = rewrite(input_steps)
        steps = list(readline_key_steps(inputs))
        for marker, _signum in case.interactive_signals:
            steps.extend(readline_key_steps(((marker, b"\x03"),)))
        return tuple(steps)
    if case.readline_interactive_inputs and not has_c_override:
        inputs = rewrite(case.readline_interactive_inputs)
        return readline_key_steps(inputs)
    if input_steps:
        inputs = rewrite(input_steps)
        return readline_key_steps(
            inputs, preserve_external_prompts=preserve_external_prompts
        )
    return ()


def replace_server_url(value, server_url):
    if isinstance(value, bytes):
        host_port = server_url.encode().rstrip(b"/").split(b"://", 1)[1]
        port = host_port.rsplit(b":", 1)[1]
        schemes = (b"http", b"https")
        hosts = (b"127.0.0.1", b"localhost")
        separator = b"://"
        port_separator = b":"
    else:
        host_port = server_url.rstrip("/").split("://", 1)[1]
        port = host_port.rsplit(":", 1)[1]
        schemes = ("http", "https")
        hosts = ("127.0.0.1", "localhost")
        separator = "://"
        port_separator = ":"
    for scheme in schemes:
        for host in hosts:
            fixture_url = scheme + separator + host + port_separator + (
                b"18080" if isinstance(value, bytes) else "18080"
            )
            replacement = scheme + separator + host + port_separator + port
            value = value.replace(fixture_url, replacement)
    return value


def normalize_server_url(value, server_url):
    if isinstance(value, bytes):
        actual_address = server_url.encode().rstrip(b"/").split(b"://", 1)[1]
        schemes = (b"http", b"https")
        hosts = (b"127.0.0.1", b"localhost")
        separator = b"://"
        port_separator = b":"
        fixture_urls = (FIXTURE_SERVER_URL, TLS_FIXTURE_SERVER_URL)
    else:
        actual_address = server_url.rstrip("/").split("://", 1)[1]
        schemes = ("http", "https")
        hosts = ("127.0.0.1", "localhost")
        separator = "://"
        port_separator = ":"
        fixture_urls = (
            FIXTURE_SERVER_URL.decode(), TLS_FIXTURE_SERVER_URL.decode()
        )
    actual_port = actual_address.rsplit(port_separator, 1)[1]
    for scheme, fixture_url in zip(schemes, fixture_urls):
        fixture_port = fixture_url.rsplit(port_separator, 1)[1].rstrip(
            b"/" if isinstance(value, bytes) else "/"
        )
        for host in hosts:
            actual_prefix = (
                scheme + separator + host + port_separator + actual_port
            )
            fixture_prefix = (
                scheme + separator + host + port_separator + fixture_port
            )
            value = value.replace(actual_prefix, fixture_prefix)
    return value


def cases_for_profile(cases, profile):
    return [
        case for case in cases
        if not case.profiles or profile in case.profiles
    ]


@dataclass(frozen=True)
class CaseOutcome:
    case_id: str
    status: str
    detail: str = ""


class CaseFailure(AssertionError):
    def __init__(self, message, timed_out=False):
        super().__init__(message)
        self.timed_out = timed_out


def fixture_directory(root, profile, case_id, implementation="c"):
    root = Path(root)
    if implementation not in ("c", "rust"):
        raise ValueError("invalid implementation: %s" % implementation)
    if implementation == "rust" and sys.platform in ("darwin", "linux"):
        platform_name = "macos" if sys.platform == "darwin" else "linux"
        platform_implementation_override = (
            root / "rust" / "platform" / platform_name / profile / case_id
        )
        if platform_implementation_override.is_dir():
            return platform_implementation_override
    override = root / implementation / profile / case_id
    if override.is_dir():
        return override
    if sys.platform == "darwin":
        platform_override = (
            root / "platform" / "macos" / profile / case_id
        )
        if platform_override.is_dir():
            return platform_override
    profile_override = root / profile / case_id
    if profile_override.is_dir():
        return profile_override
    return root / "common" / case_id


def fixture_files(directory):
    return {
        path.name: path.read_bytes()
        for path in Path(directory).iterdir()
        if path.is_file()
    }


def update_fixture_for_profile(root, profile, case_id, actual):
    root = Path(root)
    common = root / "common" / case_id
    if sys.platform == "darwin":
        profile_baseline = root / profile / case_id
        baseline = profile_baseline if profile_baseline.is_dir() else common
        platform_override = root / "platform" / "macos" / profile / case_id
        if baseline.is_dir():
            if fixture_files(baseline) == actual:
                shutil.rmtree(platform_override, ignore_errors=True)
                return baseline
            shutil.rmtree(platform_override, ignore_errors=True)
            platform_override.mkdir(parents=True, exist_ok=True)
            for name, value in actual.items():
                (platform_override / name).write_bytes(value)
            return platform_override
    destination = common
    if common.is_dir():
        existing = {p.name: p.read_bytes() for p in common.iterdir() if p.is_file()}
        if existing != actual:
            destination = Path(root) / profile / case_id
    destination.mkdir(parents=True, exist_ok=True)
    if destination == common:
        shutil.rmtree(Path(root) / profile / case_id, ignore_errors=True)
    for name, value in actual.items():
        (destination / name).write_bytes(value)
    return destination


def update_fixture_for_target(root, implementation, profile, case_id, actual,
                              platform_specific=False):
    root = Path(root)
    if implementation == "c":
        if platform_specific:
            raise ValueError("platform-specific updates are for Rust fixtures")
        c_override = root / "c" / profile / case_id
        if c_override.is_dir():
            for name, value in actual.items():
                (c_override / name).write_bytes(value)
            return c_override
        return update_fixture_for_profile(root, profile, case_id, actual)
    if implementation != "rust":
        raise ValueError("invalid implementation: %s" % implementation)
    if platform_specific:
        if sys.platform not in ("darwin", "linux"):
            raise ValueError(
                "platform-specific fixtures require Linux or macOS"
            )
        platform_name = "macos" if sys.platform == "darwin" else "linux"
        destination = (
            root / "rust" / "platform" / platform_name / profile / case_id
        )
        rust_profile = root / "rust" / profile / case_id
        baseline = (
            rust_profile if rust_profile.is_dir()
            else fixture_directory(root, profile, case_id, implementation="c")
        )
        if baseline.is_dir() and fixture_files(baseline) == actual:
            shutil.rmtree(destination, ignore_errors=True)
            return baseline
        shutil.rmtree(destination, ignore_errors=True)
        destination.mkdir(parents=True, exist_ok=True)
        for name, value in actual.items():
            (destination / name).write_bytes(value)
        return destination

    shared = fixture_directory(root, profile, case_id, implementation="c")
    existing = (
        {p.name: p.read_bytes() for p in shared.iterdir() if p.is_file()}
        if shared.is_dir() else {}
    )
    destination = Path(root) / "rust" / profile / case_id
    if existing == actual:
        shutil.rmtree(destination, ignore_errors=True)
        return shared

    shutil.rmtree(destination, ignore_errors=True)
    destination.mkdir(parents=True, exist_ok=True)
    for name, value in actual.items():
        (destination / name).write_bytes(value)
    return destination


def compare_result(case, result, fixture_dir, update_fixtures=False,
                   fixture_root=None, profile="readline", implementation="c",
                   platform_specific_update=False):
    if result.timed_out:
        raise CaseFailure(
            "case %s failed: process timed out" % case.id, timed_out=True
        )
    if result.exit_code != case.expected_status:
        raise CaseFailure("case %s failed: status: expected %s, got %s" %
                          (case.id, case.expected_status, result.exit_code))
    actual = {"status.txt": (str(result.exit_code) + "\n").encode()}
    if case.use_pty:
        terminal = normalize_contract_paths(result.terminal)
        for pattern, replacement in case.terminal_normalizations:
            terminal = re.sub(pattern, replacement, terminal)
        if implementation == "rust":
            terminal = re.sub(
                rb"/[^\r\n ]*/cadaver-rs-edit-[A-Za-z0-9]{6}",
                b"/tmp/cadaver-edit-XXXXXX",
                terminal,
            )
        actual["terminal.txt"] = terminal
    else:
        actual.update({"stdout.txt": result.stdout, "stderr.txt": result.stderr})
    if implementation == "rust":
        actual = {
            name: (
                normalize_rust_package_version(value)
                if name != "status.txt" else value
            )
            for name, value in actual.items()
        }
    fixture_dir = Path(fixture_dir)
    if update_fixtures:
        if fixture_root is not None:
            update_fixture_for_target(
                fixture_root, implementation, profile, case.id, actual,
                platform_specific=platform_specific_update,
            )
        else:
            fixture_dir.mkdir(parents=True, exist_ok=True)
            for name, value in actual.items():
                (fixture_dir / name).write_bytes(value)
        return
    errors = []
    for name, value in actual.items():
        fixture = fixture_dir / name
        if not fixture.is_file():
            errors.append(f"missing fixture {fixture}")
            continue
        expected = fixture.read_bytes()
        if implementation == "rust":
            expected = normalize_rust_package_version(expected)
        if name == "terminal.txt":
            expected = normalize_contract_paths(expected)
            for pattern, replacement in case.comparison_normalizations:
                expected = re.sub(pattern, replacement, expected, count=1)
                value = re.sub(pattern, replacement, value, count=1)
        if name == "terminal.txt" and case.id == "remote-glob-interrupt":
            # C's GLOB_NOSORT order is unstable, so compare result names only.
            pattern = rb"\b(?:item-[0-9]{4}\.txt|readme\.txt)\b"
            expected_matches = Counter(re.findall(pattern, expected))
            actual_matches = Counter(re.findall(pattern, value))
            if expected_matches != actual_matches:
                errors.append("terminal.txt: glob match contents differ")
            expected = re.sub(pattern, b"", expected)
            value = re.sub(pattern, b"", value)
        if expected != value:
            errors.append(f"{name}: expected {expected!r}, got {value!r}")
    if errors:
        raise CaseFailure("case %s failed: %s" % (case.id, "; ".join(errors)))


def run_case(binary, case, fixture_root=None, profile="readline",
             update_fixtures=False, implementation="c",
             platform_specific_update=False):
    workspace = Path(tempfile.mkdtemp(
        prefix=WORKSPACE.name + "-", dir=WORKSPACE.parent
    ))
    created_workspace = True
    server = None
    fixture_root = (
        Path(fixture_root) if fixture_root is not None
        else Path(case.fixture_dir).parent.parent
    )
    fixture = fixture_directory(
        fixture_root, profile, case.id, implementation
    )
    try:
        server = WebDAVServer()
        server._supports_locks = case.supports_locks
        server.start(
            tls_certfile=case.tls_certfile,
            tls_keyfile=case.tls_keyfile,
        )
        home = workspace / "home"
        arguments = tuple(
            str(home / "test.rc") if arg == "$HOME/test.rc"
            else str(home) if arg == "$HOME"
            else replace_server_url(
                replace_workspace_path(
                    replace_contract_path(arg), workspace
                ),
                server.url,
            )
            for arg in case.arguments
        )
        input_bytes = replace_server_url(
            replace_workspace_path(
                replace_contract_path(case.input_bytes), workspace
            ),
            server.url,
        )
        environment = {
            "LC_ALL": "C.UTF-8",
            "LANG": "C.UTF-8",
            "TERM": "xterm",
            **{
                key: (
                    replace_server_url(
                        replace_workspace_path(
                            replace_contract_path(value), workspace
                        ),
                        server.url,
                    )
                    if isinstance(value, str) else value
                )
                for key, value in case.environment.items()
            },
        }
        preload = environment.get("LD_PRELOAD")
        if isinstance(preload, str) and preload.endswith(
            "libfail-edit-temp-create.so"
        ):
            library = build_edit_temp_library()
            if sys.platform == "darwin":
                environment.pop("LD_PRELOAD", None)
                environment["DYLD_INSERT_LIBRARIES"] = str(library)
                environment["DYLD_FORCE_FLAT_NAMESPACE"] = "1"
            else:
                environment["LD_PRELOAD"] = str(library)
        setup = (lambda home, work: case.setup(home, work, server)) if case.setup else None
        result = run_program(
            Path(binary), arguments, input_bytes, workspace, environment,
            case.use_pty, case.timeout_seconds, setup=setup,
            wait_for=case.wait_for,
            input_prompt_pattern=(
                PTY_PROMPT_PATTERN
                if case.use_pty and (
                    case.prompt_gated_input
                    or implementation == "rust" and profile == "readline"
                ) else None
            ),
            wait_for_raw_mode=(
                case.use_pty and implementation == "c"
                and profile == "readline"
            ),
            interactive_inputs=readline_input_steps(
                case, profile, server.url,
                preserve_external_prompts=implementation == "c",
                implementation=implementation,
            ),
            interactive_signals=(
                ()
                if profile == "readline" and case.readline_interrupt_input
                else case.interactive_signals
            ),
            terminal_columns=(
                case.terminal_columns if profile == "readline" else 80
            ),
            fd_limit=case.fd_limit,
            process_limit=case.process_limit,
            fd_limit_after_connect=case.fd_limit_after_connect,
        )
        for stream in ("stdout", "stderr", "terminal"):
            output = getattr(result, stream)
            normalized_output = normalize_server_url(output, server.url)
            normalized_output = normalized_output.replace(
                os.fsencode(CONTRACT_DIR), CONTRACT_PATH_PREFIX
            )
            for workspace_path in (workspace.resolve(), workspace):
                normalized_output = normalized_output.replace(
                    os.fsencode(workspace_path), os.fsencode(WORKSPACE)
                )
            setattr(result, stream, normalized_output)
        compare_result(
            case, result, fixture, update_fixtures, fixture_root, profile,
            implementation, platform_specific_update,
        )
        for check in case.outcome_checks:
            check(server, workspace / "work")
    finally:
        if server is not None:
            server.close()
        if created_workspace:
            shutil.rmtree(workspace, ignore_errors=True)


def run_cases(binary, cases, fixture_root, profile, implementation,
              update_fixtures=False, platform_specific_update=False):
    outcomes = []
    for case in cases:
        try:
            run_case(
                binary, case, fixture_root, profile, update_fixtures,
                implementation, platform_specific_update,
            )
        except Exception as error:
            status = "TIMEOUT" if getattr(error, "timed_out", False) else "FAIL"
            outcomes.append(CaseOutcome(case.id, status, str(error)))
        else:
            outcomes.append(CaseOutcome(case.id, "PASS"))
    return outcomes


def main(argv=None):
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "--implementation", required=True, choices=("c", "rust")
    )
    parser.add_argument("--binary", required=True)
    parser.add_argument("--profile", required=True)
    parser.add_argument("--case")
    parser.add_argument("--update-fixtures", action="store_true")
    parser.add_argument("--update-platform-fixtures", action="store_true")
    args = parser.parse_args(argv)
    if args.update_platform_fixtures and args.implementation != "rust":
        print("platform-specific updates require the Rust implementation",
              file=sys.stderr)
        return 2
    if (
        args.update_platform_fixtures
        and sys.platform not in ("darwin", "linux")
    ):
        print(
            "platform-specific updates require Linux or macOS",
            file=sys.stderr,
        )
        return 2
    binary = Path(args.binary)
    if not binary.is_file() or not os.access(binary, os.X_OK):
        print("invalid binary: %s" % binary, file=sys.stderr)
        return 2
    if args.profile not in ("readline", "no-readline"):
        print("invalid profile: %s" % args.profile, file=sys.stderr)
        return 2
    selected = [
        case for case in cases_for_profile(CASES, args.profile)
        if args.case is None or case.id == args.case
    ]
    if args.case and not selected:
        print("unknown case: %s" % args.case, file=sys.stderr)
        return 2
    if not selected:
        print("no contract cases are registered", file=sys.stderr)
        return 2
    outcomes = run_cases(
        binary, selected, FIXTURES, args.profile, args.implementation,
        args.update_fixtures or args.update_platform_fixtures,
        args.update_platform_fixtures,
    )
    for outcome in outcomes:
        detail = outcome.detail.replace("\n", " ")
        if len(detail) > 500:
            detail = detail[:497] + "..."
        suffix = ": " + detail if detail else ""
        print(
            "%s %s/%s/%s%s" % (
                outcome.status, args.implementation, args.profile,
                outcome.case_id, suffix,
            )
        )
    counts = Counter(outcome.status for outcome in outcomes)
    print(
        "SUMMARY %s/%s: pass=%d fail=%d timeout=%d" % (
            args.implementation, args.profile, counts["PASS"],
            counts["FAIL"], counts["TIMEOUT"],
        )
    )
    return 1 if counts["FAIL"] or counts["TIMEOUT"] else 0


if __name__ == "__main__":
    raise SystemExit(main())
