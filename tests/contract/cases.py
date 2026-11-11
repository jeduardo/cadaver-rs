from dataclasses import dataclass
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
    environment: Mapping[str, str | None] = None
    setup: Setup | None = None

ROOT = Path(__file__).with_name("fixtures")
def c(id, args=(), commands=None, pty=True, status=0, environment=None, setup=None):
    return Case(id, tuple(args), (commands or "").encode(), pty, 5, status,
                ROOT / "common" / id, environment=environment or {}, setup=setup)

def rc_setup(home, _server):
    (home / "test.rc").write_text("set quiet on\n")

def netrc_setup(home, _server):
    (home / ".netrc").write_text("machine 127.0.0.1 login test password secret\n")

def auth_setup(home, server):
    server.require_auth("test", "secret")
    netrc_setup(home, server)

def successful_open_check(server, _work):
    if not server.snapshot():
        raise AssertionError("server state unavailable")

CASES = (
    c("help-short", ["-h"], pty=False, status=255), c("help-long", ["--help"], pty=False,status=255),
    c("version-short", ["-V"], pty=False, status=255), c("version-long", ["--version"], pty=False, status=255),
    c("invalid-e", ["-e"], pty=False,status=255), c("invalid-flag", ["--bogus"], pty=False,status=255),
    c("missing-url", ["http://example.invalid", "extra"], pty=False,status=255),
    c("no-url", pty=False), c("missing-home", pty=False, status=255, environment={"HOME": None}),
    c("unreadable-rc", ["-r", "/definitely/missing/cadaver.rc"], pty=False,status=0),
    c("commands-aliases", commands="h\n?\nabout\nhelp open\nopen\nclose\nquit\n"),
    c("quit-aliases", commands="exit\n"), c("bye-alias", commands="bye\n"),
    c("unknown-command", commands="not-a-command\nquit\n"),
    c("set-options", commands="set tolerant on\nset overwrite off\nset expect100 off\nset utf8 off\nset quiet on\nset searchall on\nset keepalive off\nset lockowner owner\nset lockstore locks\nset editor vi\nset client-cert cert\nset client-cert-uri uri\nset namespace urn:test\nset pager cat\nset proxy 127.0.0.1\nset proxy-port 1234\nset systemproxy off\nset searchorder abc\nset searchdorder xyz\nset debug http\nset lockscope exclusive\nset lockdepth infinity\nset searchdepth 1\nset\nunset tolerant\ndescribe tolerant\ndescribe unknown\necho hello world\nquit\n"),
    c("invalid-options", commands="set lockscope bad\nset lockdepth 9\nset searchdepth 2\nset debug nonsense\nset unknown x\nset tolerant maybe\nquit\n"),
    c("local-commands", commands="lpwd\nlcd /\nlpwd\nlls\nquit\n"),
    c("argument-errors", commands="open one two\nclose extra\nset\nunset\ndescribe\nlcd\nlls extra\nquit\n"),
    c("tolerant-flag", ["-t"], commands="quit\n"), c("tolerant-long", ["--tolerant"], commands="quit\n"),
    c("rcfile-flag", ["-r", "/dev/null"], commands="quit\n"),
    c("rcfile-controlled", ["-r", "$HOME/test.rc"], commands="quit\n", setup=rc_setup),
    c("proxy-flag", ["-p", "127.0.0.1"], commands="quit\n"),
    c("readline-prompt", commands="quit\n"), c("input-echo", commands="echo hello\nquit\n"),
    c("eof", pty=False),
    c("open-close-success", commands="open http://127.0.0.1:18080/\nclose\nquit\n", setup=auth_setup),
)
