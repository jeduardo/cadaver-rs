from dataclasses import dataclass, field
from pathlib import Path
from typing import Callable, Mapping

from webdav_server import WebDAVServer

OutcomeCheck = Callable[[WebDAVServer, Path], None]
Setup = Callable[[Path, Path, WebDAVServer], None]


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
    terminal_normalizations: tuple[tuple[bytes, bytes], ...] = ()


ROOT = Path(__file__).with_name("fixtures")
PROGRESS_NORMALIZATION = (
    rb"\rProgress: \[[=> ]+\] +[0-9]+\.[0-9]% of [0-9]+ bytes", b""
)


def c(id, args=(), commands=None, pty=True, status=0, environment=None,
      setup=None, wait_for=None, outcome_checks=(), terminal_normalizations=()):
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
        terminal_normalizations=terminal_normalizations,
    )


def rc_setup(home, _work, _server):
    (home / "test.rc").write_text("set tolerant\n")


def netrc_setup(home, _work, _server):
    (home / ".netrc").write_text(
        "machine 127.0.0.1 login test password secret\n"
    )


def auth_setup(home, work, server):
    server.require_auth("test", "secret")
    netrc_setup(home, work, server)


def authenticated_open_check(server, _work):
    if server.authenticated_request_count == 0:
        raise AssertionError("open did not use authenticated WebDAV access")


def resource_setup(_home, _work, server):
    from webdav_server import ResourceState
    states = (
        ResourceState("/collection/name with space", False, b"resource bytes\n",
                      server.FIXED_TIME, {}, None, (), ()),
        ResourceState("/collection/delete-target.txt", False, b"delete me\n",
                      server.FIXED_TIME, {}, None, (), ()),
    )
    with server._lock:
        for state in states:
            server._resources[state.path] = state


def resource_changes_check(server, _work):
    state = server.snapshot()
    if "/collection/name with space" not in state:
        raise AssertionError("encoded-name resource missing")
    for path in ("/collection/copied.txt", "/collection/moved.txt",
                 "/collection/canonical-copy.txt", "/collection/delete-target.txt",
                 "/collection/renamed-source.txt"):
        if path in state:
            raise AssertionError("temporary or deleted resource remains: " + path)
    moved = state.get("/collection/canonical-moved.txt")
    if moved is None or moved.content != b"Hello, WebDAV!\n":
        raise AssertionError("canonical move destination has unexpected content")
    if "/collection/made/" not in state:
        raise AssertionError("created collection missing")
    preserved = state.get("/collection/preserved.txt")
    if preserved is None or preserved.content != b"Hello, WebDAV!\n":
        raise AssertionError("preserved copy has unexpected content")
    renamed = state.get("/collection/renamed.txt")
    if renamed is None or renamed.content != b"Hello, WebDAV!\n":
        raise AssertionError("renamed resource has unexpected content")
    if "/collection/readme.txt" in state:
        raise AssertionError("renamed source remains")
    for path in ("/collection/copied.txt", "/collection/moved.txt"):
        if path in state:
            raise AssertionError("cp/mv temporary resource remains: " + path)


def missing_resource_check(server, _work):
    state = server.snapshot()
    if "/missing" in state:
        raise AssertionError("missing resource unexpectedly exists")
    for path in ("/collection/missing-copy.txt", "/collection/missing-move.txt",
                 "/collection/missing-alias-copy.txt",
                 "/collection/missing-alias-move.txt"):
        if path in state:
            raise AssertionError("missing resource unexpectedly exists: " + path)


def server_errors_setup(_home, work, _server):
    (work / "controlled-upload.txt").write_bytes(b"controlled upload\n")


def transfer_missing_check(server, work):
    for name in ("missing-parent/destination.txt", "resume-missing.txt"):
        if (work / name).exists():
            raise AssertionError("failed download created local path: " + name)
    absent_get = work / "absent.txt"
    if not absent_get.is_file():
        raise AssertionError("missing remote GET did not create destination")
    if absent_get.read_bytes() != b"":
        raise AssertionError("missing remote GET destination is not empty")
    for name in ("absent-local.txt", "absent-multi.txt"):
        if (work / name).exists():
            raise AssertionError("missing local upload source exists: " + name)
    state = server.snapshot()
    expected_paths = {"/", "/collection/", "/collection/readme.txt"}
    if set(state) != expected_paths:
        raise AssertionError("failed transfers changed remote paths")
    if state["/collection/readme.txt"].content != b"Hello, WebDAV!\n":
        raise AssertionError("failed transfer changed existing resource bytes")


def server_errors_check(server, _work):
    state = server.snapshot()
    expected_paths = {"/", "/collection/", "/collection/readme.txt"}
    if set(state) != expected_paths:
        raise AssertionError("failed server operations changed remote paths")
    if state["/collection/readme.txt"].content != b"Hello, WebDAV!\n":
        raise AssertionError("failed server operation changed existing bytes")


def transfer_setup(home, work, server):
    from webdav_server import ResourceState
    (work / "upload space-☃.txt").write_bytes("uploaded ☃\n".encode())
    (work / "second upload.txt").write_bytes(b"second upload\n")
    (work / "download-target.txt").write_bytes(b"Hello,")
    state = ResourceState("/collection/second.txt", False, b"second remote\n",
                          server.FIXED_TIME, {}, None, (), ())
    with server._lock:
        server._resources[state.path] = state


def content_edit_check(server, _work):
    state = server.snapshot().get("/collection/readme.txt")
    if state is None or state.content != b"Hello, WebDAV!\nedited\n":
        raise AssertionError("edited remote content differs")


def transfer_outcome_check(server, work):
    for name, expected in (("readme copy.txt", b"Hello, WebDAV!\n"),
                           ("readme.txt", b"Hello, WebDAV!\n"),
                           ("download-target.txt", b"Hello, WebDAV!\n"),
                           ("second.txt", b"second remote\n")):
        if (work / name).read_bytes() != expected:
            raise AssertionError("downloaded bytes differ for " + name)
    state = server.snapshot()
    for name, expected in (("/collection/standalone upload-☃.txt", "uploaded ☃\n".encode()),
                           ("/collection/upload space-☃.txt", "uploaded ☃\n".encode()),
                           ("/collection/second upload.txt", b"second upload\n")):
        if state[name].content != expected:
            raise AssertionError("uploaded bytes differ for " + name)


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
    c("local-commands", commands="lpwd\nlcd .\nlpwd\nlls .\nquit\n",
      terminal_normalizations=((rb"/private/tmp/", b"/tmp/"),)),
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
    c("resource-commands", commands=(
        "open http://127.0.0.1:18080/\nls\ncd collection\npwd\nls\n"
        "mkcol canonical-made\nrmcol canonical-made\nmkdir made\n"
        "copy readme.txt canonical-copy.txt\n"
        "move canonical-copy.txt canonical-moved.txt\n"
        "delete delete-target.txt\n"
        "cp readme.txt copied.txt\nmv copied.txt moved.txt\n"
        "rm moved.txt\ncp readme.txt preserved.txt\n"
        "rename readme.txt renamed.txt\nquit\n"
    ), setup=resource_setup,
      outcome_checks=(resource_changes_check,)),
    c("resource-missing", commands=(
        "open http://127.0.0.1:18080/\ncd collection\n"
        "delete absent.txt\ncopy absent.txt missing-copy.txt\n"
        "move absent.txt missing-move.txt\nrm absent.txt\n"
        "cp absent.txt missing-alias-copy.txt\n"
        "mv absent.txt missing-alias-move.txt\nls missing\nquit\n"
    ), outcome_checks=(missing_resource_check,)),
    c("get-put-transfer", commands=(
        "open http://127.0.0.1:18080/\ncd collection\nget readme.txt 'readme copy.txt'\n"
        "resumeget readme.txt download-target.txt\n"
        "put 'upload space-☃.txt' 'standalone upload-☃.txt'\n"
        "mget readme.txt second.txt\n"
        "mput 'upload space-☃.txt' 'second upload.txt'\nquit\n"
    ), setup=transfer_setup,
       outcome_checks=(transfer_outcome_check,),
       terminal_normalizations=(PROGRESS_NORMALIZATION,)),
    c("content-commands", commands=(
        "open http://127.0.0.1:18080/\ncd collection\n"
        "cat readme.txt\nhead readme.txt\n"
        "set pager /work/tests/contract/helpers/fake-pager.py\n"
        "less readme.txt\nmore readme.txt\n"
        "set editor /work/tests/contract/helpers/fake-editor.py\n"
        "edit readme.txt\nquit\n"
    ), setup=resource_setup,
       environment={"PAGER": "/work/tests/contract/helpers/fake-pager.py",
                    "EDITOR": "/work/tests/contract/helpers/fake-editor.py"},
       outcome_checks=(content_edit_check,),
       terminal_normalizations=(
           PROGRESS_NORMALIZATION,
           (rb"/tmp/cadaver-edit-[A-Za-z0-9]{6}",
            b"/tmp/cadaver-edit-XXXXXX"),
       )),
    c("transfer-missing", commands=(
        "open http://127.0.0.1:18080/\n"
        "get absent.txt\nget collection/readme.txt "
        "missing-parent/destination.txt\n"
        "resumeget collection/readme.txt resume-missing.txt\n"
        "put absent-local.txt\nmput absent-multi.txt\nquit\n"
    ), outcome_checks=(transfer_missing_check,),
       terminal_normalizations=(PROGRESS_NORMALIZATION,)),
    c("server-errors", commands=(
        "open http://127.0.0.1:18080/\nmkcol collection\n"
        "put controlled-upload.txt missing-parent/blocked.txt\n"
        "get absent.txt\nquit\n"
    ), setup=server_errors_setup,
       outcome_checks=(server_errors_check,),
       terminal_normalizations=(PROGRESS_NORMALIZATION,)),
)
