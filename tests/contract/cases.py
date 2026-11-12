from dataclasses import dataclass, field
from pathlib import Path
from typing import Callable, Mapping

from webdav_server import WebDAVServer

OutcomeCheck = Callable[[WebDAVServer, Path], None]
Setup = Callable[[Path, WebDAVServer], None]


@dataclass(frozen=True)
class Case:
    id: str
    arguments: tuple[str, ...]
    input_bytes: bytes
    use_pty: bool
    timeout_seconds: float
    expected_status: int
    fixture_dir: Path
    outcome_checks: tuple[OutcomeCheck, ...] = ()
    environment: Mapping[str, str | None] = field(default_factory=dict)
    setup: Setup | None = None
    wait_for: bytes | None = None


ROOT = Path(__file__).with_name("fixtures")


def c(id, args=(), commands=None, pty=True, status=0, environment=None,
      setup=None, wait_for=None, outcome_checks=()):
    return Case(
        id=id,
        arguments=tuple(args),
        input_bytes=(commands or "").encode(),
        use_pty=pty,
        timeout_seconds=5,
        expected_status=status,
        fixture_dir=ROOT / "common" / id,
        outcome_checks=outcome_checks,
        environment=environment or {},
        setup=setup,
        wait_for=wait_for,
    )


def rc_setup(home, _server):
    (home / "test.rc").write_text("set tolerant\n")


def netrc_setup(home, _server):
    (home / ".netrc").write_text(
        "machine 127.0.0.1 login test password secret\n"
    )


def auth_setup(home, server):
    server.require_auth("test", "secret")
    netrc_setup(home, server)


def authenticated_open_check(server, _work):
    if server.authenticated_request_count == 0:
        raise AssertionError("open did not use authenticated WebDAV access")


CASES = (
    c("help-short", ["-h"], pty=False, status=255),
    c("help-long", ["--help"], pty=False, status=255),
    c("version-short", ["-V"], pty=False, status=255),
    c("version-long", ["--version"], pty=False, status=255),
    c("invalid-e", ["-e"], pty=False, status=255),
    c("invalid-flag", ["--bogus"], pty=False, status=255),
    c("missing-url", ["http://example.invalid", "extra"],
      pty=False, status=255),
    c("no-url", pty=False),
    c("missing-home", pty=False, status=255, environment={"HOME": None}),
    c("unreadable-rc", ["-r", "$HOME"], pty=False, status=0),
    c("commands-aliases", commands=(
        "h\n?\nabout\nhelp open\nopen\nclose\nquit\n"
    )),
    c("quit-aliases", commands="exit\n"),
    c("bye-alias", commands="bye\n"),
    c("unknown-command", commands="not-a-command\nquit\n"),
    c("set-options", commands=(
        "set tolerant\nunset overwrite\nset expect100\nunset utf8\n"
        "set quiet\nset searchall\nunset keepalive\n"
        "set lockowner owner\nset lockstore locks\nset editor vi\n"
        "set client-cert cert\nset client-cert-uri uri\n"
        "set namespace urn:test\nset pager cat\nset proxy 127.0.0.1\n"
        "set proxy-port 1234\nunset systemproxy\n"
        "set searchorder abc\nset searchdorder xyz\nset debug http\n"
        "set lockscope exclusive\nset lockdepth infinity\n"
        "set searchdepth 1\nset\nunset tolerant\n"
        "describe tolerant\ndescribe unknown\necho hello world\nquit\n"
    )),
    c("invalid-options", commands=(
        "set lockscope bad\nset lockdepth 9\nset searchdepth 1\n"
        "set\nset searchdepth 2\nset debug nonsense\n"
        "set unknown x\nset tolerant maybe\nset\nquit\n"
    )),
    c("local-commands", commands="lpwd\nlcd .\nlpwd\nlls .\nquit\n"),
    c("argument-errors", commands=(
        "open one two\nclose extra\nset\nunset\ndescribe\n"
        "lcd\nlls extra\nquit\n"
    )),
    c("tolerant-flag", ["-t"], commands="quit\n"),
    c("tolerant-long", ["--tolerant"], commands="quit\n"),
    c("rcfile-flag", ["-r", "/dev/null"], commands="quit\n"),
    c("rcfile-controlled", ["--rcfile", "$HOME/test.rc"],
      commands="set\nquit\n", setup=rc_setup),
    c("proxy-flag", ["-p", "127.0.0.1"], commands="quit\n"),
    c("proxy-long", ["--proxy", "127.0.0.1"], commands="quit\n"),
    c("readline-prompt", commands="quit\n"),
    c("input-echo", commands="echo hello\nquit\n"),
    c("eof", commands="\x04", wait_for=b"dav:!> "),
    c("open-close-success", commands=(
        "open http://127.0.0.1:18080/\npwd\nclose\nquit\n"
    ), setup=auth_setup,
      outcome_checks=(authenticated_open_check,)),
)
