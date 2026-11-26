from dataclasses import dataclass, field, replace
from email.utils import formatdate
from pathlib import Path
import signal
import sys
import time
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
    interactive_inputs: tuple[tuple[bytes | None, bytes], ...] = ()
    c_interactive_inputs: Mapping[
        str, tuple[tuple[bytes | None, bytes], ...]
    ] = field(default_factory=dict)
    readline_interactive_inputs: tuple[tuple[bytes | None, bytes], ...] = ()
    interactive_signals: tuple[tuple[bytes, int], ...] = ()
    tls_certfile: Path | None = None
    tls_keyfile: Path | None = None
    fd_limit: int | None = None
    fd_limit_after_connect: int | None = None
    process_limit: int | None = None
    profiles: tuple[str, ...] = ()
    terminal_normalizations: tuple[tuple[bytes, bytes], ...] = ()
    comparison_normalizations: tuple[tuple[bytes, bytes], ...] = ()
    terminal_columns: int = 80
    readline_interrupt_input: bool = False
    prompt_gated_input: bool = True
    supports_locks: bool = False


ROOT = Path(__file__).with_name("fixtures")
NO_CHANGE_EDITOR = (
    "/usr/bin/true" if sys.platform == "darwin" else "/bin/true"
)
PROGRESS_NORMALIZATION = (
    rb"\rProgress: \[[=> ]+\] +[0-9]+\.[0-9]% of [0-9]+ bytes", b""
)


def c(id, args=(), commands=None, pty=True, status=0, environment=None,
      setup=None, wait_for=None, outcome_checks=(), terminal_normalizations=(),
      comparison_normalizations=(), interactive_inputs=(),
      c_interactive_inputs=None, readline_interactive_inputs=(),
      interactive_signals=(),
      tls_certfile=None, tls_keyfile=None, fd_limit=None,
      fd_limit_after_connect=None, process_limit=None, profiles=(),
      terminal_columns=80, readline_interrupt_input=False,
      prompt_gated_input=True, supports_locks=False):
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
        interactive_inputs=interactive_inputs,
        c_interactive_inputs=c_interactive_inputs or {},
        readline_interactive_inputs=readline_interactive_inputs,
        interactive_signals=interactive_signals,
        tls_certfile=tls_certfile,
        tls_keyfile=tls_keyfile,
        fd_limit=fd_limit,
        fd_limit_after_connect=fd_limit_after_connect,
        process_limit=process_limit,
        profiles=tuple(profiles),
        terminal_normalizations=terminal_normalizations,
        comparison_normalizations=comparison_normalizations,
        terminal_columns=terminal_columns,
        readline_interrupt_input=readline_interrupt_input,
        prompt_gated_input=prompt_gated_input,
        supports_locks=supports_locks,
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


TLS_HANDSHAKE_NORMALIZATION = (
    rb"(?m)^TLS handshake completed: protocol version [^\r\n]+, "
    rb"cipher [^\r\n]+\r?\n",
    b"",
)

AUTH_TOO_LONG = b"a" * 256 + b"\n"
C_AUTH_PASSWORD_TOO_LONG_INPUTS = (
    (b"dav:!> ", b"open http://127.0.0.1:18080/\n"),
    (b"Username: ", b"test\n"),
    (b"Password: ", AUTH_TOO_LONG),
    (b"Username: ", b"\x04"),
    (b"dav:!> ", b"quit\n"),
)

def quit_rc_setup(home, _work, _server):
    (home / "test.rc").write_text("quit\n")

def default_editor_setup(_home, work, _server):
    (work / "vi").symlink_to(
        Path(__file__).with_name("helpers") / "fake-editor.py"
    )

def verbose_rc_setup(home, _work, _server):
    (home / "test.rc").write_text("unset quiet\n")

def non_webdav_setup(_home, _work, server):
    server._supports_dav = False
    server._supports_executable = False
    server._propfind_status = 405

def options_error_setup(_home, _work, server):
    server._options_status = 500

def remote_glob_short_href_setup(_home, _work, server):
    server._propfind_href_overrides["/collection/readme.txt"] = "/"

def mismatched_propfind_href_setup(_home, _work, server):
    server._propfind_href_overrides["/collection/"] = "/collection/alias/"

def mismatched_propfind_href_check(server, _work):
    if set(server.snapshot()) != {
            "/", "/collection/", "/collection/readme.txt"}:
        raise AssertionError("mismatched href changed remote resources")

def unknown_time_setup(_home, _work, server):
    path = "/collection/readme.txt"
    state = server.snapshot()[path]
    with server._lock:
        server._resources[path] = replace(
            state, modified="not an HTTP date"
        )

def recent_time_setup(_home, _work, server):
    path = "/collection/readme.txt"
    state = server.snapshot()[path]
    recent = formatdate(time.time() - 60, usegmt=True)
    with server._lock:
        server._resources[path] = replace(state, modified=recent)

def completion_setup(home, work, server):
    search_setup(home, work, server)
    (work / "not-a-directory").write_text("file\n")
    server._completion_state = server.snapshot()

def completion_check(server, work):
    if server.snapshot() != server._completion_state:
        raise AssertionError("completion changed remote resources")
    downloads = {
        "readme.txt": b"Hello, WebDAV!\n",
        "deep.txt": b"deep",
    }
    for name, expected in downloads.items():
        if (work / name).read_bytes() != expected:
            raise AssertionError("completion selected the wrong remote file")

def reconnect_transfer_setup(_home, _work, server):
    server._drop_next_get = True

def reconnect_transfer_check(server, work):
    content = (work / "readme.txt").read_bytes()
    if content != b"Hello, WebDAV!\n":
        raise AssertionError("reconnected transfer wrote different bytes")

def empty_resource_setup(_home, _work, server):
    from webdav_server import ResourceState
    state = ResourceState(
        "/collection/empty.txt", False, b"", server.FIXED_TIME,
        {}, None, (), (),
    )
    with server._lock:
        server._resources[state.path] = state

def auth_prompt_setup(_home, _work, server):
    server.require_auth("test", "secret")

def auth_upload_setup(home, work, server):
    auth_prompt_setup(home, work, server)
    (work / "empty-upload.txt").write_bytes(b"")

def auth_retry_check(server, _work):
    if server.authenticated_request_count < 2:
        raise AssertionError("logout did not require a new login")

def auth_rejection_check(server, _work):
    if server.authentication_challenge_count < 3:
        raise AssertionError("repeated rejected credentials were not tested")

def auth_glob_failure_check(server, _work):
    if server.authentication_challenge_count < 5:
        raise AssertionError("glob and transfer rejected credentials")

def nested_remote_glob_setup(_home, _work, server):
    from webdav_server import ResourceState

    with server._lock:
        server._resources["/collection/nested/"] = ResourceState(
            "/collection/nested/", True, b"", server.FIXED_TIME,
            {}, None, (), (),
        )
        server._resources["/collection/nested/deep.txt"] = ResourceState(
            "/collection/nested/deep.txt", False, b"deep",
            server.FIXED_TIME, {}, None, (), (),
        )
        server._resources["/collection/nested/folder/"] = ResourceState(
            "/collection/nested/folder/", True, b"",
            server.FIXED_TIME, {}, None, (), (),
        )

def nested_remote_glob_check(server, work):
    if (work / "deep.txt").read_bytes() != b"deep":
        raise AssertionError("nested remote glob downloaded wrong bytes")
    if "/collection/nested/deep.txt" not in server.snapshot():
        raise AssertionError("nested remote glob changed remote resources")

def remote_glob_check(server, work):
    downloads = {
        "readme.txt": b"Hello, WebDAV!\n",
        "delete-target.txt": b"delete me\n",
    }
    for name, expected in downloads.items():
        if (work / name).read_bytes() != expected:
            raise AssertionError("remote glob downloaded unexpected bytes")
    state = server.snapshot()
    if set(state) != {
            "/", "/collection/", "/collection/readme.txt",
            "/collection/name with space",
            "/collection/delete-target.txt"}:
        raise AssertionError("remote glob changed server resources")

def remote_glob_interrupt_setup(_home, _work, server):
    from webdav_server import ResourceState

    with server._lock:
        for index in range(500):
            path = f"/collection/item-{index:04}.txt"
            server._resources[path] = ResourceState(
                path, False, b"item", server.FIXED_TIME, {}, None, (), (),
            )

def remote_glob_interrupt_check(server, _work):
    state = server.snapshot()
    for index in range(500):
        path = f"/collection/item-{index:04}.txt"
        if state[path].content != b"item":
            raise AssertionError("glob interruption changed remote content")

def remote_glob_error_setup(_home, _work, server):
    server._propfind_path_statuses["/collection/missing/"] = 503

def remote_glob_error_check(server, _work):
    if set(server.snapshot()) != {
            "/", "/collection/", "/collection/readme.txt"}:
        raise AssertionError("failed remote glob changed resources")

def remote_glob_missing_check(server, work):
    downloaded = work / "no-such-*.txt"
    if not downloaded.is_file() or downloaded.read_bytes() != b"":
        raise AssertionError("unmatched glob did not create empty output")
    if set(server.snapshot()) != {
            "/", "/collection/", "/collection/readme.txt",
            "/collection/name with space",
            "/collection/delete-target.txt"}:
        raise AssertionError("unmatched remote glob changed server resources")

def open_missing_collection_check(server, _work):
    expected = {"/", "/collection/", "/collection/readme.txt"}
    if set(server.snapshot()) != expected:
        raise AssertionError("failed open changed server resources")

def redirected_collection_setup(_home, _work, server):
    path = "/collection/copy-target/"
    with server._lock:
        server._resources[path] = replace(
            server._resources["/collection/"], path=path
        )
    server._propfind_redirects[path.rstrip("/")] = (
        server.url.rstrip("/") + path
    )

def redirected_collection_check(server, _work):
    state = server.snapshot()
    copied = state.get("/collection/copy-target/readme.txt")
    if copied is None or copied.content != b"Hello, WebDAV!\n":
        raise AssertionError("redirected collection copy is missing")
    if state["/collection/readme.txt"].content != b"Hello, WebDAV!\n":
        raise AssertionError("redirected copy changed its source")

def get_existing_setup(_home, work, _server):
    (work / "existing-target.txt").write_bytes(b"keep this local file\n")

def get_existing_check(server, work):
    existing = (work / "existing-target.txt").read_bytes()
    if existing != b"keep this local file\n":
        raise AssertionError("existing download target was overwritten")
    if (work / "alternate.txt").read_bytes() != b"Hello, WebDAV!\n":
        raise AssertionError("alternate download target has wrong content")
    remote_content = server.snapshot()["/collection/readme.txt"].content
    if remote_content != b"Hello, WebDAV!\n":
        raise AssertionError("download changed remote content")

def get_cancel_setup(_home, work, _server):
    (work / "readme.txt").write_bytes(b"keep this local file\n")

def get_cancel_check(server, work):
    if (work / "readme.txt").read_bytes() != b"keep this local file\n":
        raise AssertionError("cancelled download changed the local file")
    state = server.snapshot()
    if state["/collection/readme.txt"].content != b"Hello, WebDAV!\n":
        raise AssertionError("cancelled download changed remote content")

def local_commands_setup(_home, work, _server):
    (work / "not-a-directory").write_text("file\n")

def transfer_missing_setup(_home, work, _server):
    (work / "resume-directory").mkdir()

def property_commands_check(server, _work):
    state = server.snapshot()["/collection/readme.txt"]
    expected = {"{http://apache.org/dav/props/}executable": "F"}
    if state.properties != expected:
        raise AssertionError("property commands left unexpected values")
    if state.content != b"Hello, WebDAV!\n":
        raise AssertionError("property commands changed resource content")

def property_errors_check(server, _work):
    state = server.snapshot()
    if set(state) != {"/", "/collection/", "/collection/readme.txt"}:
        raise AssertionError("property errors changed remote resources")
    resource = state["/collection/readme.txt"]
    if resource.properties:
        raise AssertionError("property errors changed stored properties")
    if resource.content != b"Hello, WebDAV!\n":
        raise AssertionError("property errors changed resource content")

def chexec_options_failure_setup(_home, _work, server):
    server._options_path_statuses["/collection/readme.txt"] = 503

def propfind_status_setup(_home, _work, server):
    server._propfind_property_errors["/collection/readme.txt"] = {
        "{DAV:}getcontentlength": 403,
        "{DAV:}getlastmodified": 403,
        "{DAV:}lockdiscovery": 403,
    }

def executable_resource_setup(_home, _work, server):
    path = "/collection/readme.txt"
    state = server._resources[path]
    properties = dict(state.properties)
    properties["{http://apache.org/dav/props/}executable"] = "T"
    server._resources[path] = replace(state, properties=properties)

def executable_resource_check(server, _work):
    content = server.snapshot()["/collection/readme.txt"].content
    if content != b"Hello, WebDAV!\n":
        raise AssertionError("listing changed executable resource bytes")

def property_no_result_setup(_home, _work, server):
    server._omit_missing_prop_status = True

def property_allprop_error_setup(_home, _work, server):
    server._allprop_property_errors = {"{urn:example}broken": 403}

def lock_no_token_check(server, _work):
    if server.snapshot()["/collection/readme.txt"].lock_token is not None:
        raise AssertionError("canceled unlock changed remote lock state")

def lock_commands_check(server, _work):
    state = server.snapshot()
    for path, resource in state.items():
        if resource.lock_token or resource.additional_locks:
            raise AssertionError("lock command left a server lock on " + path)

def delete_locked_resource_setup(_home, work, _server):
    (work / "lock-target.txt").write_bytes(b"temporary lock target\n")

def delete_locked_resource_check(server, _work):
    state = server.snapshot()
    if "/collection/lock-target.txt" in state:
        raise AssertionError("deleted resource remains on the server")
    if any(resource.lock_token or resource.additional_locks
           for resource in state.values()):
        raise AssertionError("delete left a remembered server lock")

def lock_redirect_setup(_home, _work, server):
    server._lock_redirects["/collection/readme.txt"] = (
        server.url.rstrip("/") + "/collection/renamed.txt"
    )

def unusual_lock_setup(_home, _work, server):
    from webdav_server import LockState

    path = "/collection/readme.txt"
    state = server._resources[path]
    lock = LockState(
        "opaquelocktoken:contract", "owner@example.test", "shared",
        "infinity", "Second-30",
    )
    with server._lock:
        server._resources[path] = replace(
            state,
            lock_token=lock.token,
            lock_owner=lock.owner,
            lock_scope=lock.scope,
            lock_depth=lock.depth,
            lock_timeout=lock.timeout,
        )

def omitted_lock_timeout_setup(home, work, server):
    unusual_lock_setup(home, work, server)
    server._omit_lock_timeout = True

def unusual_lock_check(server, _work):
    lock = server.snapshot()["/collection/readme.txt"]
    if (lock.lock_token, lock.lock_owner, lock.lock_scope, lock.lock_depth,
            lock.lock_timeout) != (
                "opaquelocktoken:contract", "owner@example.test", "shared",
                "infinity", "Second-30"):
        raise AssertionError("lock display changed the server lock")

def lock_setup(_home, _work, server):
    path = "/collection/readme.txt"
    with server._lock:
        server._resources[path] = replace(
            server._resources[path],
            lock_token="opaquelocktoken:seed",
            lock_owner="mailto:seed@example.test",
            lock_scope="shared",
            lock_depth="0",
            lock_timeout="Second-300",
        )

def lock_steal_check(server, _work):
    state = server.snapshot()["/collection/readme.txt"]
    if state.lock_token or state.additional_locks:
        raise AssertionError("unlock did not clear the stolen server lock")

def lock_errors_check(server, _work):
    state = server.snapshot()
    if any(
        resource.lock_token or resource.additional_locks
        for resource in state.values()
    ):
        raise AssertionError("lock errors changed server lock state")

def unsupported_extensions_setup(_home, _work, server):
    server._supports_locks = False
    server._supports_executable = False

def unsupported_extensions_check(server, _work):
    state = server.snapshot()
    if set(state) != {"/", "/collection/", "/collection/readme.txt"}:
        raise AssertionError("unsupported commands changed remote resources")
    for path, resource in state.items():
        has_state = (
            resource.properties or resource.lock_token
            or resource.additional_locks
        )
        if has_state:
            raise AssertionError(
                "unsupported commands changed resource state: " + path
            )
    if state["/collection/readme.txt"].content != b"Hello, WebDAV!\n":
        raise AssertionError("unsupported commands changed resource content")

def search_prop_close_without_current_setup(home, work, server):
    search_setup(home, work, server)
    server._search_response_body = (
        b"<D:multistatus xmlns:D='DAV:'><D:response>"
        b"<D:href>/outer</D:href><D:prop><D:response>"
        b"<D:href>/inner</D:href></D:response></D:prop>"
        b"</D:response></D:multistatus>"
    )

def search_response_close_without_current_setup(home, work, server):
    search_setup(home, work, server)
    server._search_response_body = (
        b"<D:multistatus xmlns:D='DAV:'><D:response>"
        b"<D:href>/outer</D:href><D:response>"
        b"<D:href>/inner</D:href></D:response>"
        b"</D:response></D:multistatus>"
    )

def search_prop_outside_response_setup(home, work, server):
    search_setup(home, work, server)
    server._search_response_body = (
        b"<D:multistatus xmlns:D='DAV:'><D:prop/></D:multistatus>"
    )

def search_malformed_response_setup(home, work, server):
    search_setup(home, work, server)
    server._search_response_body = (
        b"<D:multistatus xmlns:D='DAV:'><D:response>"
        b"<D:propstat><D:prop/></D:propstat></D:response>"
        b"</D:multistatus>"
    )

def search_setup(_home, _work, server):
    from webdav_server import ResourceState

    with server._lock:
        readme_path = "/collection/readme.txt"
        server._resources[readme_path] = replace(
            server._resources[readme_path],
            properties={
                "{DAV:}author": "Alice",
                "{urn:example}color": "red",
            },
        )
        resources = (
            ResourceState(
                "/collection/short.txt", False, b"short",
                server.FIXED_TIME,
                {"{DAV:}author": "Bob", "{urn:example}color": "green"},
                None, (), (),
            ),
            ResourceState(
                "/collection/long.txt", False, b"x" * 120,
                server.FIXED_TIME,
                {"{DAV:}author": "Alice", "{urn:example}color": "blue"},
                None, (), (),
            ),
            ResourceState(
                "/collection/nested/", True, b"",
                server.FIXED_TIME, {}, None, (), (),
            ),
            ResourceState(
                "/collection/nested/deep.txt", False, b"deep",
                server.FIXED_TIME,
                {"{DAV:}author": "Alice", "{urn:example}color": "yellow"},
                None, (), (),
            ),
        )
        for resource in resources:
            server._resources[resource.path] = resource
    server._search_initial_state = server.snapshot()

def search_pager_setup(home, work, server):
    from webdav_server import ResourceState

    search_setup(home, work, server)
    with server._lock:
        for index in range(12):
            path = f"/collection/pager-{index:02d}.txt"
            server._resources[path] = ResourceState(
                path, False, b"pager result", server.FIXED_TIME,
                {}, None, (), (),
            )
    server._search_pager_initial_state = server.snapshot()

def search_pager_check(server, _work):
    if server.snapshot() != server._search_pager_initial_state:
        raise AssertionError("paged SEARCH changed remote resources")

def search_outcome_check(server, _work):
    state = server.snapshot()
    if state != server._search_initial_state:
        raise AssertionError("SEARCH changed remote resource state")
    expected_paths = {
        "/", "/collection/", "/collection/readme.txt",
        "/collection/short.txt", "/collection/long.txt",
        "/collection/nested/", "/collection/nested/deep.txt",
    }
    if set(state) != expected_paths:
        raise AssertionError("SEARCH changed remote resource paths")
    for path, expected in (
        ("/collection/readme.txt", b"Hello, WebDAV!\n"),
        ("/collection/short.txt", b"short"),
        ("/collection/long.txt", b"x" * 120),
        ("/collection/nested/deep.txt", b"deep"),
    ):
        if state[path].content != expected:
            raise AssertionError("SEARCH changed resource bytes: " + path)
    expected_properties = {
        "/collection/readme.txt": {
            "{DAV:}author": "Alice", "{urn:example}color": "red",
        },
        "/collection/short.txt": {
            "{DAV:}author": "Bob", "{urn:example}color": "green",
        },
        "/collection/long.txt": {
            "{DAV:}author": "Alice", "{urn:example}color": "blue",
        },
        "/collection/nested/deep.txt": {
            "{DAV:}author": "Alice", "{urn:example}color": "yellow",
        },
    }
    for path, resource in state.items():
        if resource.properties != expected_properties.get(path, {}):
            raise AssertionError("SEARCH changed properties: " + path)

def search_errors_check(server, _work):
    from webdav_server import ResourceState

    expected_state = {
        "/": ResourceState(
            "/", True, b"", server.FIXED_TIME, {}, None, (), (),
        ),
    }
    if server.snapshot() != expected_state:
        raise AssertionError("failed SEARCH case changed remote state")

def version_prop_close_without_current_setup(_home, _work, server):
    path = "/collection/readme.txt"
    state = server._resources[path]
    server._resources[path] = replace(state, versions=(state.content,))
    server._report_response_body = (
        b"<D:multistatus xmlns:D='DAV:'><D:response>"
        b"<D:href>/outer</D:href><D:prop><D:response>"
        b"<D:href>/inner</D:href></D:response></D:prop>"
        b"</D:response></D:multistatus>"
    )

def version_prop_outside_response_setup(_home, _work, server):
    path = "/collection/readme.txt"
    state = server._resources[path]
    server._resources[path] = replace(state, versions=(state.content,))
    server._report_response_body = (
        b"<D:multistatus xmlns:D='DAV:'><D:prop/><D:ignored/>"
        b"</D:multistatus>"
    )

def version_href_outside_response_setup(_home, _work, server):
    path = "/collection/readme.txt"
    state = server._resources[path]
    server._resources[path] = replace(state, versions=(state.content,))
    server._report_response_body = (
        b"<D:multistatus xmlns:D='DAV:'><D:href>"
        b"/collection/readme.txt</D:href></D:multistatus>"
    )

def version_malformed_report_setup(_home, _work, server):
    path = "/collection/readme.txt"
    state = server._resources[path]
    server._resources[path] = replace(state, versions=(state.content,))
    server._report_response_body = (
        b"<D:multistatus xmlns:D='DAV:'><D:response>"
        b"<D:propstat><D:prop/></D:propstat></D:response>"
        b"</D:multistatus>"
    )

def version_malformed_report_check(server, _work):
    state = server.snapshot()["/collection/readme.txt"]
    if state.content != b"Hello, WebDAV!\n" or not state.versions:
        raise AssertionError("malformed report changed versioned content")

def versioning_setup(_home, work, server):
    (work / "version-two.txt").write_bytes(b"Version two content\n")
    (work / "discarded.txt").write_bytes(b"Discarded content\n")
    server._versioning_initial_state = server.snapshot()

def versioning_check(server, _work):
    path = "/collection/readme.txt"
    initial = server._versioning_initial_state
    expected = dict(initial)
    expected[path] = replace(
        initial[path],
        content=b"Version two content\n",
        properties={"{DAV:}checked-in": path + "?version=2"},
        versions=(b"Hello, WebDAV!\n", b"Version two content\n"),
        labels=("release-1",),
    )
    actual = server.snapshot()
    if actual != expected:
        changed = {
            item: (expected.get(item), actual.get(item))
            for item in set(expected) | set(actual)
            if expected.get(item) != actual.get(item)
        }
        raise AssertionError(
            "versioning commands left unexpected state: " + repr(changed)
        )

def versioning_errors_setup(_home, _work, server):
    server._versioning_initial_state = server.snapshot()

def versioning_errors_check(server, _work):
    if server.snapshot() != server._versioning_initial_state:
        raise AssertionError("versioning errors changed remote state")

def versioning_unsupported_setup(_home, _work, server):
    server._supports_versioning = False
    server._versioning_initial_state = server.snapshot()

def versioning_unsupported_check(server, _work):
    if server.snapshot() != server._versioning_initial_state:
        raise AssertionError("unsupported versioning changed remote state")

def logout_setup(home, work, server):
    auth_setup(home, work, server)

def logout_check(server, _work):
    if server.authentication_challenge_count < 2:
        raise AssertionError("logout did not clear cached authentication")
    if server.authenticated_request_count < 2:
        raise AssertionError(
            "logout did not reauthenticate after the next request"
        )

def edit_upload_failure_setup(_home, _work, server):
    server._put_status = 500

def edit_upload_failure_check(server, _work):
    content = server.snapshot()["/collection/readme.txt"].content
    if content != b"Hello, WebDAV!\n":
        raise AssertionError("declined edit upload changed server bytes")

def edit_vcr_probe_failure_setup(_home, _work, server):
    server._propfind_path_failures[
        "/collection/readme.txt"
    ] = (503, 2)

def edit_lock_failure_setup(_home, _work, server):
    server._lock_status = 423

def edit_options_failure_setup(_home, _work, server):
    server._options_path_statuses["/collection/readme.txt"] = 503

def edit_lock_failure_check(server, _work):
    state = server.snapshot()["/collection/readme.txt"]
    if state.content != b"Hello, WebDAV!\n" or state.lock_token is not None:
        raise AssertionError("failed edit lock changed remote state")

def edit_etag_success_setup(_home, _work, server):
    server._etags["/collection/readme.txt"] = '"v1"'

def edit_etag_success_check(server, work):
    content_edit_check(server, work)
    if server._etags["/collection/readme.txt"] != '"updated"':
        raise AssertionError("successful edit did not update the ETag")

def edit_versioned_check(server, _work):
    state = server.snapshot()["/collection/readme.txt"]
    if state.content != b"Hello, WebDAV!\nedited\n":
        raise AssertionError("versioned edit content differs")
    if len(state.versions) != 2 or state.versions[-1] != state.content:
        raise AssertionError("versioned edit was not checked in")
    if "{DAV:}checked-out" in state.properties:
        raise AssertionError("versioned edit remained checked out")

def edit_etag_conflict_setup(_home, _work, server):
    path = "/collection/readme.txt"
    server._etags[path] = '"v1"'
    server._etag_conflict_after_get = (
        path, b"Concurrent update\n", '"v2"'
    )

def edit_etag_conflict_check(server, _work):
    path = "/collection/readme.txt"
    state = server.snapshot()[path]
    if state.content != b"Concurrent update\n":
        raise AssertionError("edit overwrote the concurrent update")
    if server._etags[path] != '"v2"':
        raise AssertionError("edit changed the concurrent ETag")

def plain_transfer_check(_server, work):
    if (work / "readme.txt").read_bytes() != b"Hello, WebDAV!\n":
        raise AssertionError("plain transfer downloaded the wrong bytes")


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
        "open http://127.0.0.1:18080/\ncd collection\n"
        "get readme.txt 'readme copy.txt'\n"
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
       ), comparison_normalizations=(
           (rb"server: BaseHTTP(?:/0\.6)? Python/[0-9.]+",
            b"server: BaseHTTP Python/VERSION"),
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


ADDED_CASES = tuple(
    replace(case, prompt_gated_input=False, supports_locks=True)
    for case in (
    c("missing-rcfile", ["-r", "/does-not-exist"], pty=False, status=0),
    c("remote-completion", profiles=("readline",),
          setup=completion_setup, outcome_checks=(completion_check,),
          environment={"USER": "contract", "HOSTNAME": "fixture"},
          interactive_inputs=(
            (b"dav:!> ", b"help\t\n"),
            (b"dav:!> ", b"help \t\n"),
            (b"dav:!> ", b"lls not-a-d\t\n"),
            (b"dav:!> ", b"open http://127.0.0.1:18080/\n"),
            (b"dav:/> ", b"mget \t\n"),
            (b"dav:/> ", b"cd collection\n"),
            (b"dav:/collection/> ", b"mget \t\n"),
            (b"dav:/collection/> ", b"mget read\t\n"),
            (b"dav:/collection/> ", b"mget nested/de\t\n"),
            (b"dav:/collection/> ", b"mget ../\t\n"),
            (b"dav:/collection/> ", b"mget missing/x\t\n"),
            (b"dav:/collection/> ", b"quit\n"),
          ), terminal_normalizations=(PROGRESS_NORMALIZATION,)),
    c("pager-default-fallback", commands=(
            "open http://127.0.0.1:18080/\n"
            "less collection/readme.txt\nquit\n"
        ), pty=False, environment={"PAGER": None},
           outcome_checks=(property_errors_check,)),
    c("local-ls-failure", commands="lls .\nquit\n",
          environment={"PATH": ""}),
    c("ls-fork-failure", commands="lls .\nquit\n", process_limit=1),
    c("rcfile-quit", ["--rcfile", "$HOME/test.rc"],
          setup=quit_rc_setup),
    c("proxy-port-cli", args=("-p", "127.0.0.1:18081",
                                   "http://127.0.0.1:18080/"),
          interactive_inputs=((b"dav:!> ", b"quit\n"),)),
    c("system-proxy-option", commands=(
            "set systemproxy\nopen http://127.0.0.1:18080/\nquit\n"
        ), environment={
            "http_proxy": None, "https_proxy": None, "HTTP_PROXY": None,
            "HTTPS_PROXY": None, "ALL_PROXY": None, "all_proxy": None,
        }),
    c("blank-command", commands="\n# comment\necho value#comment\nquit\n"),
    c("command-line-url", args=("http://127.0.0.1:18080/",),
          environment={"USER": "contract", "HOSTNAME": "fixture"},
          interactive_inputs=((b"dav:/> ", b"quit\n"),)),
    c("signal-connected", status=255,
          interactive_inputs=((b"dav:!> ",
                               b"open http://127.0.0.1:18080/\n"),),
          interactive_signals=((b"dav:/> ", signal.SIGINT),),
          readline_interrupt_input=True),
    c("signal-interrupt", status=255,
          interactive_signals=((b"dav:!> ", signal.SIGINT),),
          readline_interrupt_input=True),
    c("auth-prompt", setup=auth_prompt_setup, interactive_inputs=(
            (b"dav:!> ", b"open http://127.0.0.1:18080/\n"),
            (b"Username: ", b"test\n"),
            (b"Password: ", b"secret\n"),
            (b"dav:/> ", b"quit\n"),
        )),
    c("auth-repeated-rejection", setup=auth_prompt_setup,
          outcome_checks=(auth_rejection_check,), interactive_inputs=(
            (b"dav:!> ", b"open http://127.0.0.1:18080/\n"),
            (b"Username: ", b"wrong\n"),
            (b"Password: ", b"wrong\n"),
            (b"Username: ", b"wrong\n"),
            (b"Password: ", b"wrong\n"),
            (b"dav:!> ", b"quit\n"),
          )),
    c("auth-retry", setup=auth_prompt_setup,
          outcome_checks=(auth_retry_check,), interactive_inputs=(
            (b"dav:!> ", b"open http://127.0.0.1:18080/\n"),
            (b"Username: ", b"test\n"),
            (b"Password: ", b"secret\n"),
            (b"dav:/> ", b"logout\nget collection/readme.txt\n"),
            (b"Username: ", b"test\n"),
            (b"Password: ", b"secret\n"),
            (b"dav:/> ", b"quit\n"),
        )),
    c("auth-remote-glob-failure", setup=auth_prompt_setup,
          outcome_checks=(auth_glob_failure_check,), interactive_inputs=(
            (b"dav:!> ", b"open http://127.0.0.1:18080/\n"),
            (b"Username: ", b"test\n"),
            (b"Password: ", b"secret\n"),
            (b"dav:/> ", b"logout\n"),
            (b"dav:/> ", b"mget collection/*.txt\n"),
            (b"Username: ", b"wrong\n"),
            (b"Password: ", b"wrong\n"),
            (b"Username: ", b"wrong\n"),
            (b"Password: ", b"wrong\n"),
            (b"Username: ", b"wrong\n"),
            (b"Password: ", b"wrong\n"),
            (b"Username: ", b"wrong\n"),
            (b"Password: ", b"wrong\n"),
            (b"dav:/> ", b"quit\n"),
          )),
    c("auth-upload-retry", setup=auth_upload_setup,
          outcome_checks=(auth_retry_check,), interactive_inputs=(
            (b"dav:!> ", b"open http://127.0.0.1:18080/\n"),
            (b"Username: ", b"test\n"),
            (b"Password: ", b"secret\n"),
            (b"dav:/> ", b"logout\nput empty-upload.txt\n"),
            (b"Username: ", b"test\n"),
            (b"Password: ", b"secret\n"),
            (b"dav:/> ", b"quit\n"),
        )),
    c("auth-abort-username", setup=auth_prompt_setup,
          interactive_inputs=(
            (b"dav:!> ", b"open http://127.0.0.1:18080/\n"),
            (b"Username: ", b"\x04"),
            (b"dav:!> ", b"\x04"),
        )),
    c("auth-abort-password", setup=auth_prompt_setup,
          interactive_inputs=(
            (b"dav:!> ", b"open http://127.0.0.1:18080/\n"),
            (b"Username: ", b"test\n"),
            (b"Password: ", b"\x04"),
            (b"dav:!> ", b"\x04"),
        )),
    c("auth-username-too-long", setup=auth_prompt_setup,
          interactive_inputs=(
            (b"dav:!> ", b"open http://127.0.0.1:18080/\n"),
            (b"Username: ", AUTH_TOO_LONG),
            (b"dav:!> ", b"\x04"),
        ), c_interactive_inputs={
            "no-readline": (
                (b"dav:!> ", b"open http://127.0.0.1:18080/\n"),
                (b"Username: ", AUTH_TOO_LONG),
                (b"Password: ", b"\x04"),
                (b"dav:!> ", b"quit\n"),
            ),
        }),
    c("auth-password-too-long", setup=auth_prompt_setup,
          interactive_inputs=(
            (b"dav:!> ", b"open http://127.0.0.1:18080/\n"),
            (b"Username: ", b"test\n"),
            (b"Password: ", AUTH_TOO_LONG),
            (b"dav:!> ", b"\x04"),
        ), c_interactive_inputs={
            "readline": C_AUTH_PASSWORD_TOO_LONG_INPUTS,
            "no-readline": C_AUTH_PASSWORD_TOO_LONG_INPUTS,
        }),
    c("open-missing-collection", commands=(
            "open http://127.0.0.1:18080/missing\nquit\n"
        ), outcome_checks=(open_missing_collection_check,)),
    c("open-non-webdav", ["-t"], commands=(
            "open http://127.0.0.1:18080/\nquit\n"
        ), setup=non_webdav_setup),
    c("open-status", ["-r", "$HOME/test.rc"], commands=(
            "open http://localhost:18080/\nquit\n"
        ), setup=verbose_rc_setup),
    c("invalid-native-character", interactive_inputs=(
            (b"dav:!> ", b"open http://127.0.0.1:18080/\n"),
            (b"dav:/> ", b"unset utf8\n"),
            (b"dav:/> ", b"propget collection/readme.txt invalid-\xff\n"),
            (b"dav:/> ", b"quit\n"),
        )),
    c("open-options-error", commands=(
            "open http://127.0.0.1:18080/\nquit\n"
        ), setup=options_error_setup),
    c("open-connection-refused", commands=(
            "open http://127.0.0.1:18081/\nquit\n"
        )),
    c("open-proxy-refused", commands=(
            "set proxy 127.0.0.1\nset proxy-port 18081\n"
            "open http://127.0.0.1:18080/\nquit\n"
        )),
    c("open-dns-failure", commands=(
            "open http://cadaver-contract.invalid/\nquit\n"
        )),
    c("open-unsupported-scheme", commands=(
            "open ftp://127.0.0.1/\nquit\n"
        )),
    c("client-cert-invalid", commands=(
            "set client-cert /not/a/client/certificate.pem\n"
            "open https://127.0.0.1:18080/\nquit\n"
        )),
    c("tls-cert-mismatch", ["-r", "$HOME/test.rc"],
          setup=verbose_rc_setup, interactive_inputs=(
            (b"dav:!> ", b"open https://127.0.0.1:18080/\n"),
            (b"Do you wish to accept the certificate? (y/n) ", b"y\n"),
            (b"dav:/> ", b"quit\n"),
          ), tls_certfile=ROOT / "tls" / "server-wrong-identity.pem",
          tls_keyfile=ROOT / "tls" / "server-wrong-identity.key",
          comparison_normalizations=(TLS_HANDSHAKE_NORMALIZATION,)),
    c("tls-cert-no-identity", ["-r", "$HOME/test.rc"],
          setup=verbose_rc_setup, interactive_inputs=(
            (b"dav:!> ", b"open https://127.0.0.1:18080/\n"),
            (b"Do you wish to accept the certificate? (y/n) ", b"y\n"),
            (b"dav:/> ", b"quit\n"),
          ), tls_certfile=ROOT / "tls" / "server-no-identity.pem",
          tls_keyfile=ROOT / "tls" / "server-no-identity.key",
          comparison_normalizations=(TLS_HANDSHAKE_NORMALIZATION,)),
    c("tls-cert-reject", ["-r", "$HOME/test.rc"],
          commands="open https://127.0.0.1:18080/\n", pty=False,
          setup=verbose_rc_setup,
          tls_certfile=ROOT / "tls" / "server-wrong-identity.pem",
          tls_keyfile=ROOT / "tls" / "server-wrong-identity.key"),
    c("client-cert-encrypted", ["-r", "$HOME/test.rc"],
          setup=verbose_rc_setup, interactive_inputs=(
            (b"dav:!> ", b"set client-cert "
             b"/work/tests/contract/fixtures/tls/client-encrypted.p12\n"),
            (b"dav:!> ", b"open https://127.0.0.1:18080/\n"),
            (b"Decryption password: ", b"bad\n"),
            (b"Decryption password: ", b"secret\n"),
            (b"Do you wish to accept the certificate? (y/n) ", b"y\n"),
            (b"dav:/> ", b"quit\n"),
          ), tls_certfile=ROOT / "tls" / "server-wrong-identity.pem",
          tls_keyfile=ROOT / "tls" / "server-wrong-identity.key",
          comparison_normalizations=(TLS_HANDSHAKE_NORMALIZATION,)),
    c("client-cert-uri-encrypted", ["-r", "$HOME/test.rc"],
          setup=verbose_rc_setup, interactive_inputs=(
            (b"dav:!> ", b"set client-cert-uri "
             b"file:///work/tests/contract/fixtures/tls/"
             b"client-encrypted.pem\n"),
            (b"dav:!> ", b"open https://127.0.0.1:18080/\n"),
            (b"Decryption password: ", b"bad\n"),
            (b"Decryption password: ", b"secret\n"),
            (b"Do you wish to accept the certificate? (y/n) ", b"y\n"),
            (b"dav:/> ", b"quit\n"),
          ), tls_certfile=ROOT / "tls" / "server-wrong-identity.pem",
          tls_keyfile=ROOT / "tls" / "server-wrong-identity.key",
          comparison_normalizations=(TLS_HANDSHAKE_NORMALIZATION,),
          terminal_columns=160),
    c("remote-glob", commands=(
            "open http://127.0.0.1:18080/\ncd collection\n"
            "mget *.txt\nquit\n"
        ), setup=resource_setup, outcome_checks=(remote_glob_check,),
           terminal_normalizations=(PROGRESS_NORMALIZATION,)),
    c("remote-glob-nested", commands=(
            "open http://127.0.0.1:18080/\ncd collection\n"
            "mget nested/*.txt\nmget nested/*/\nquit\n"
        ), setup=nested_remote_glob_setup,
           outcome_checks=(nested_remote_glob_check,),
           terminal_normalizations=(PROGRESS_NORMALIZATION,)),
    c("remote-glob-interrupt", setup=remote_glob_interrupt_setup,
          outcome_checks=(remote_glob_interrupt_check,), interactive_inputs=(
            (b"dav:!> ", b"open http://127.0.0.1:18080/\n"),
            (b"dav:/> ", b"cd collection\n"),
            (b"dav:/collection/> ", b"echo *.txt\n"),
            (b"dav:/collection/> ", b"quit\n"),
          ), interactive_signals=((b"[Matching...", signal.SIGINT),)),
    c("remote-glob-file-prefix", commands=(
            "open http://127.0.0.1:18080/\n"
            "echo collection/readme.txt/*\n"
            "echo collection/readme.txt*/\n"
            "echo collection/readme.txt*/*\n"
            "echo collection/*.txt/child\n"
            "echo collection/r*/\nquit\n"
        ), outcome_checks=(remote_glob_error_check,)),
    c("remote-glob-short-href", commands=(
            "open http://127.0.0.1:18080/\ncd collection\n"
            "echo *.txt\nquit\n"
        ), setup=remote_glob_short_href_setup,
           outcome_checks=(remote_glob_error_check,)),
    c("remote-glob-propfind-error", commands=(
            "open http://127.0.0.1:18080/\ncd collection\n"
            "mget missing/*.txt\nquit\n"
        ), setup=remote_glob_error_setup,
           outcome_checks=(remote_glob_error_check,)),
    c("remote-glob-missing", commands=(
            "open http://127.0.0.1:18080/\ncd collection\n"
            "mget no-such-*.txt\nquit\n"
        ), setup=resource_setup,
           outcome_checks=(remote_glob_missing_check,),
           terminal_normalizations=(PROGRESS_NORMALIZATION,)),
    c("cd-mismatched-href", commands=(
            "open http://127.0.0.1:18080/\ncd collection\nquit\n"
        ), setup=mismatched_propfind_href_setup,
           outcome_checks=(mismatched_propfind_href_check,)),
    c("ls-unknown-time", commands=(
            "open http://127.0.0.1:18080/\nls collection\nquit\n"
        ), setup=unknown_time_setup, environment={"TZ": "UTC"}),
    c("ls-recent-time", commands=(
            "open http://127.0.0.1:18080/\nls collection\nquit\n"
        ), setup=recent_time_setup, environment={"TZ": "UTC"},
          terminal_normalizations=(
              (rb"(?:Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec)"
               rb"[ \t]+\d{1,2} \d{2}:\d{2}", b"<recent-time>"),
          )),
    c("copy-redirected-collection", commands=(
            "open http://127.0.0.1:18080/\n"
            "copy collection/readme.txt collection/copy-target\nquit\n"
        ), setup=redirected_collection_setup,
           outcome_checks=(redirected_collection_check,)),
    c("get-existing-destination", setup=get_existing_setup,
          outcome_checks=(get_existing_check,), interactive_inputs=(
            (b"dav:!> ", b"open http://127.0.0.1:18080/\n"),
            (b"dav:/> ",
             b"get collection/readme.txt existing-target.txt\n"),
            (b"Enter local filename for `collection/readme.txt': ",
             b"alternate.txt\n"),
            (b"dav:/> ", b"quit\n"),
          ), terminal_normalizations=(PROGRESS_NORMALIZATION,)),
    c("get-cancel", commands=(
            "open http://127.0.0.1:18080/\ncd collection\n"
            "get readme.txt\n\nquit\n"
        ), setup=get_cancel_setup, outcome_checks=(get_cancel_check,),
          readline_interactive_inputs=(
              (b"dav:!> ", b"open http://127.0.0.1:18080/\n"),
              (b"dav:/> ", b"cd collection\n"),
              (b"dav:/collection/> ", b"get readme.txt\n"),
              (b"Enter local filename for `readme.txt': ", b"\n"),
              (b"dav:/collection/> ", b"quit\n"),
          )),
    c("zero-length-get", commands=(
            "open http://127.0.0.1:18080/\ncd collection\n"
            "get empty.txt\nquit\n"
        ), setup=empty_resource_setup),
    c("plain-transfer", commands=(
            "open http://127.0.0.1:18080/\n"
            "get collection/readme.txt\nquit\n"
        ), pty=False, setup=resource_setup,
          outcome_checks=(plain_transfer_check,)),
    c("get-reconnect", commands=(
            "open http://127.0.0.1:18080/\n"
            "get collection/readme.txt\nquit\n"
        ), setup=reconnect_transfer_setup,
           outcome_checks=(reconnect_transfer_check,),
           terminal_normalizations=(PROGRESS_NORMALIZATION,)),
    c("pager-signal-recover", interactive_inputs=(
            (b"dav:!> ", b"open http://127.0.0.1:18080/\n"),
            (b"dav:/> ", b"less collection/readme.txt\n"),
            (b"dav:/> ", b"quit\n"),
        ), interactive_signals=((b"PAGER_CHILD_READY", signal.SIGINT),),
          environment={
              "PAGER": "/work/tests/contract/helpers/fake-pager-signal.py",
          }),
    c("pager-spawn-failure", commands=(
            "open http://127.0.0.1:18080/\n"
            "less collection/readme.txt\nquit\n"
        ), environment={
            "PAGER": "/work/tests/contract/helpers/fake-pager.py",
        }, fd_limit=10),
    c("edit-default-editor", commands=(
            "open http://127.0.0.1:18080/\n"
            "edit collection/readme.txt\nquit\n"
        ), setup=default_editor_setup,
          environment={
              "EDITOR": None,
              "PATH": "/tmp/cadaver-contract/work:/usr/bin:/bin",
          }, outcome_checks=(content_edit_check,),
          terminal_normalizations=(
              PROGRESS_NORMALIZATION,
              (rb"/tmp/cadaver-edit-[A-Za-z0-9]{6}",
               b"/tmp/cadaver-edit-XXXXXX"),
          )),
    c("edit-temp-socket", commands=(
            "open http://127.0.0.1:18080/\n"
            "edit collection/readme.txt\nquit\n"
        ), environment={
            "EDITOR": "/work/tests/contract/helpers/fake-editor-socket.py",
        }, outcome_checks=(edit_lock_failure_check,),
           terminal_normalizations=(
               PROGRESS_NORMALIZATION,
               (rb"/tmp/cadaver-edit-[A-Za-z0-9]{6}",
                b"/tmp/cadaver-edit-XXXXXX"),
           )),
    c("edit-temp-create-failure",
          commands=(
              "open http://127.0.0.1:18080/\n"
              "edit collection/readme.txt\nquit\n"
          ), environment={
              "LD_PRELOAD": "/work/tests/helpers/libfail-edit-temp-create.so",
          }, outcome_checks=(edit_lock_failure_check,),
          terminal_normalizations=(
               (rb"/tmp/cadaver-edit-[A-Za-z0-9]{6}",
                b"/tmp/cadaver-edit-XXXXXX"),
           )),
    c("edit-vcr-probe-failure", setup=edit_vcr_probe_failure_setup,
          outcome_checks=(content_edit_check,), commands=(
              "open http://127.0.0.1:18080/\n"
              "edit collection/readme.txt\nquit\n"
          ), environment={
              "EDITOR": "/work/tests/contract/helpers/fake-editor.py",
          }, terminal_normalizations=(
              PROGRESS_NORMALIZATION,
              (rb"/tmp/cadaver-edit-[A-Za-z0-9]{6}",
               b"/tmp/cadaver-edit-XXXXXX"),
          )),
    c("edit-options-failure", setup=edit_options_failure_setup,
          outcome_checks=(edit_lock_failure_check,), commands=(
              "open http://127.0.0.1:18080/\n"
              "edit collection/readme.txt\nquit\n"
          ), environment={"EDITOR": NO_CHANGE_EDITOR},
           terminal_normalizations=(
               PROGRESS_NORMALIZATION,
               (rb"/tmp/cadaver-edit-[A-Za-z0-9]{6}",
                b"/tmp/cadaver-edit-XXXXXX"),
           )),
    c("edit-no-change-keeps-lock", commands=(
            "open http://127.0.0.1:18080/\n"
            "lock collection/readme.txt\n"
            "edit collection/readme.txt\nshowlocks\n"
            "unlock collection/readme.txt\nquit\n"
        ), environment={"EDITOR": NO_CHANGE_EDITOR},
           outcome_checks=(edit_lock_failure_check,),
           terminal_normalizations=(
               PROGRESS_NORMALIZATION,
               (rb"/tmp/cadaver-edit-[A-Za-z0-9]{6}",
                b"/tmp/cadaver-edit-XXXXXX"),
           )),
    c("edit-lock-failure", setup=edit_lock_failure_setup,
          outcome_checks=(edit_lock_failure_check,), commands=(
              "open http://127.0.0.1:18080/\n"
              "edit collection/readme.txt\nquit\n"
          )),
    c("edit-versioned-resource", commands=(
            "open http://127.0.0.1:18080/\n"
            "version collection/readme.txt\n"
            "edit collection/readme.txt\nquit\n"
        ), environment={
            "EDITOR": "/work/tests/contract/helpers/fake-editor.py",
        }, outcome_checks=(edit_versioned_check,),
           terminal_normalizations=(
               PROGRESS_NORMALIZATION,
               (rb"/tmp/cadaver-edit-[A-Za-z0-9]{6}",
                b"/tmp/cadaver-edit-XXXXXX"),
           )),
    c("edit-etag-update", setup=edit_etag_success_setup,
          outcome_checks=(edit_etag_success_check,), commands=(
              "open http://127.0.0.1:18080/\n"
              "edit collection/readme.txt\nquit\n"
          ), environment={
              "EDITOR": "/work/tests/contract/helpers/fake-editor.py",
          }, terminal_normalizations=(
              PROGRESS_NORMALIZATION,
              (rb"/tmp/cadaver-edit-[A-Za-z0-9]{6}",
               b"/tmp/cadaver-edit-XXXXXX"),
          )),
    c("edit-etag-conflict", setup=edit_etag_conflict_setup,
          outcome_checks=(edit_etag_conflict_check,), interactive_inputs=(
            (b"dav:!> ", b"open http://127.0.0.1:18080/\n"),
            (b"dav:/> ", b"edit collection/readme.txt\n"),
            (b"Try uploading again (y/n)? ", b"n\n"),
            (b"dav:/> ", b"quit\n"),
          ), environment={
              "EDITOR": "/work/tests/contract/helpers/fake-editor.py",
          }, terminal_normalizations=(
              PROGRESS_NORMALIZATION,
              (rb"/tmp/cadaver-edit-[A-Za-z0-9]{6}",
               b"/tmp/cadaver-edit-XXXXXX"),
          )),
    c("edit-temp-removed", interactive_inputs=(
            (b"dav:!> ", b"open http://127.0.0.1:18080/\n"),
            (b"dav:/> ", b"edit collection/readme.txt\n"),
            (b"dav:/> ", b"quit\n"),
        ), environment={
            "EDITOR": "/work/tests/contract/helpers/fake-editor-remove.py",
        }, outcome_checks=(edit_upload_failure_check,),
           terminal_normalizations=(
               (rb"/tmp/cadaver-edit-[A-Za-z0-9]{6}",
                b"/tmp/cadaver-edit-XXXXXX"),
           )),
    c("edit-upload-retry", setup=edit_upload_failure_setup,
          interactive_inputs=(
            (b"dav:!> ", b"open http://127.0.0.1:18080/\n"),
            (b"dav:/> ", b"edit collection/readme.txt\n"),
            (b"Try uploading again (y/n)? ", b"n\n"),
            (b"dav:/> ", b"quit\n"),
          ), environment={
              "EDITOR": "/work/tests/contract/helpers/fake-editor.py",
          }, outcome_checks=(edit_upload_failure_check,),
           terminal_normalizations=(
               (rb"/tmp/cadaver-edit-[A-Za-z0-9]{6}",
                b"/tmp/cadaver-edit-XXXXXX"),
           )),
    c("propnames-empty", commands=(
            "open http://127.0.0.1:18080/\n"
            "propnames collection/readme.txt\nquit\n"
        ), outcome_checks=(property_errors_check,)),
    c("property-commands", commands=(
            "open http://127.0.0.1:18080/\ncd collection\n"
            "set namespace urn:example\npropset readme.txt color blue\n"
            "propget readme.txt color\nchexec + readme.txt\n"
            "propnames readme.txt\npropget readme.txt\n"
            "propdel readme.txt color\nchexec - readme.txt\n"
            "propget readme.txt color\nchexec x readme.txt\nquit\n"
        ), outcome_checks=(property_commands_check,)),
    c("chexec-options-failure", commands=(
            "open http://127.0.0.1:18080/\n"
            "chexec + collection/readme.txt\nquit\n"
        ), setup=chexec_options_failure_setup,
           outcome_checks=(property_errors_check,)),
    c("property-errors", commands=(
            "open http://127.0.0.1:18080/\ncd collection\n"
            "set namespace urn:example\npropget readme.txt missing\n"
            "propset absent.txt color blue\npropdel absent.txt color\n"
            "propnames absent.txt\nchexec + absent.txt\n"
            "chexec x readme.txt\nquit\n"
        ), outcome_checks=(property_errors_check,)),
    c("ls-executable-resource", commands=(
            "open http://127.0.0.1:18080/\nls collection/\nquit\n"
        ), setup=executable_resource_setup,
           outcome_checks=(executable_resource_check,)),
    c("propfind-status-errors", commands=(
            "open http://127.0.0.1:18080/\nls collection/\n"
            "discover collection/readme.txt\n"
            "steal collection/readme.txt\nquit\n"
        ), setup=propfind_status_setup,
           outcome_checks=(property_errors_check,)),
    c("property-no-result", commands=(
            "open http://127.0.0.1:18080/\n"
            "propget collection/readme.txt missing\nquit\n"
        ), setup=property_no_result_setup,
           outcome_checks=(property_errors_check,)),
    c("property-allprop-error", commands=(
            "open http://127.0.0.1:18080/\n"
            "propget collection/readme.txt\nquit\n"
        ), setup=property_allprop_error_setup,
           outcome_checks=(property_errors_check,)),
    c("unlock-with-token", setup=lock_setup,
          outcome_checks=(lock_steal_check,), interactive_inputs=(
            (b"dav:!> ", b"open http://127.0.0.1:18080/\n"),
            (b"dav:/> ", b"unlock collection/readme.txt\n"),
            (b"Enter locktoken: ", b"opaquelocktoken:seed\n"),
            (b"dav:/> ", b"quit\n"),
        )),
    c("unlock-without-token", interactive_inputs=(
            (b"dav:!> ", b"open http://127.0.0.1:18080/\n"),
            (b"dav:/> ", b"unlock collection/readme.txt\n"),
            (b"Enter locktoken: ", b"\n"),
            (b"dav:/> ", b"quit\n"),
        ), outcome_checks=(lock_no_token_check,)),
    c("delete-locked-resource", commands=(
            "open http://127.0.0.1:18080/\n"
            "put lock-target.txt collection/lock-target.txt\n"
            "lock collection/lock-target.txt\n"
            "delete collection/lock-target.txt\nshowlocks\nquit\n"
        ), setup=delete_locked_resource_setup,
           outcome_checks=(delete_locked_resource_check,)),
    c("lock-redirect", commands=(
            "open http://127.0.0.1:18080/\n"
            "lock collection/readme.txt\nquit\n"
        ), setup=lock_redirect_setup,
           outcome_checks=(lock_errors_check,)),
    c("lock-display-optional-timeout", commands=(
            "open http://127.0.0.1:18080/\n"
            "discover collection/readme.txt\nquit\n"
        ), setup=omitted_lock_timeout_setup,
           outcome_checks=(unusual_lock_check,)),
    c("lock-display-fields", commands=(
            "open http://127.0.0.1:18080/\n"
            "discover collection/readme.txt\nquit\n"
        ), setup=unusual_lock_setup,
           outcome_checks=(unusual_lock_check,)),
    c("lock-commands", commands=(
            "open http://127.0.0.1:18080/\n"
            "set lockowner mailto:owner@example.test\n"
            "set lockscope shared\nset lockdepth 0\nlock collection/\n"
            "showlocks\ndiscover collection/\n"
            "discover collection/readme.txt\nunlock collection/\n"
            "showlocks\nset lockdepth infinity\nset lockscope exclusive\n"
            "lock collection/\ndiscover collection/readme.txt\n"
            "showlocks\nunlock collection/\ndiscover collection/\n"
            "showlocks\nquit\n"
        ), outcome_checks=(lock_commands_check,)),
    c("lock-steal", commands=(
            "open http://127.0.0.1:18080/\nshowlocks\n"
            "discover collection/readme.txt\nshowlocks\n"
            "steal collection/readme.txt\nshowlocks\n"
            "unlock collection/readme.txt\ndiscover collection/readme.txt\n"
            "showlocks\nquit\n"
        ), setup=lock_setup, outcome_checks=(lock_steal_check,)),
    c("lock-errors", commands=(
            "open http://127.0.0.1:18080/\n"
            "set lockowner mailto:owner@example.test\n"
            "set lockscope exclusive\nset lockdepth 0\n"
            "lock collection/readme.txt\nlock collection/readme.txt\n"
            "showlocks\nunlock collection/readme.txt\nshowlocks\n"
            "lock absent.txt\ndiscover absent.txt\nsteal absent.txt\n"
            "set lockscope invalid\nset lockscope\n"
            "set lockdepth 4\nset lockdepth\nquit\n"
        ), outcome_checks=(lock_errors_check,)),
    c("extension-unsupported", commands=(
            "open http://127.0.0.1:18080/\ncd collection\n"
            "chexec + readme.txt\nlock readme.txt\n"
            "discover readme.txt\nsteal readme.txt\nshowlocks\nquit\n"
        ), setup=unsupported_extensions_setup,
           outcome_checks=(unsupported_extensions_check,)),
    c("search-commands", commands=(
            "open http://127.0.0.1:18080/\ncd collection\n"
            "unset searchall\nset searchdepth 0\n"
            "search getcontentlength = 0\nset searchdepth 1\n"
            "search getcontentlength < 100\nset searchdepth infinity\n"
            "search author = Alice\nset searchall\n"
            "search getcontentlength < 100\nsearch author = Alice\n"
            "set searchorder \"getcontentlength author\"\n"
            "search getcontentlength < 100\nunset searchorder\n"
            "set searchdorder \"getcontentlength author\"\n"
            "search getcontentlength < 100\nunset searchdorder\n"
            "set searchorder \"   \"\nsearch getcontentlength < 100\n"
            "unset searchorder\n"
            "search getcontentlength ~ 15\nquit\n"
        ), setup=search_setup, outcome_checks=(search_outcome_check,),
           comparison_normalizations=(
               (rb"Found 1 results", b"Found 1 result"),
           )),
    c("search-dead-properties", setup=search_setup,
          outcome_checks=(search_outcome_check,), interactive_inputs=(
            (b"dav:!> ", b"open http://127.0.0.1:18080/\n"),
            (b"dav:/> ", b"cd collection\n"),
            (b"dav:/collection/> ", b"set searchall\n"),
            (b"dav:/collection/> ", b"search author = Alice\n"),
            (b"dav:/collection/> ", b"quit\n"),
          )),
    c("search-grammar", commands=(
            "open http://127.0.0.1:18080/\ncd collection\n"
            "unset searchall\nset searchdepth infinity\n"
            "search getcontentlength >= 100\n"
            "search getcontentlength <= 5\n"
            "search getcontentlength > 4\n"
            "search getcontentlength <> 5\n"
            "search getcontentlength != 5\n"
            "search getcontentlength = -1\n"
            "search getcontentlength = +15\n"
            "search author = 'Alice'\n"
            "search author = 'Alice Bob'\n"
            "search author like A*\n"
            "search contains 'Hello'\n"
            "search contains 'Hello WebDAV'\n"
            "search contains WebDAV\n"
            "search (author = Alice or author = Bob) and "
            "getcontentlength < 100\n"
            "search not author = Alice\n"
            "quit\n"
        ), setup=search_setup, outcome_checks=(search_outcome_check,),
           comparison_normalizations=(
               (rb"Found 1 results", b"Found 1 result"),
               (rb"Found 1 results", b"Found 1 result"),
           ),
           terminal_columns=120),
    c("search-pager", setup=search_pager_setup,
          outcome_checks=(search_pager_check,), interactive_inputs=(
            (b"dav:!> ", b"open http://127.0.0.1:18080/\n"),
            (b"dav:/> ", b"cd collection\nset searchdepth infinity\n"
             b"search getcontentlength >= 0\n"),
            (b"-- Enter to More, 'q' to QUIT --", b"q\n"),
            (b"dav:/collection/> ", b"quit\n"),
          )),
    c("search-prop-close-without-current", commands=(
            "open http://127.0.0.1:18080/\ncd collection\n"
            "search author = Alice\nquit\n"
        ), setup=search_prop_close_without_current_setup,
           outcome_checks=(search_outcome_check,)),
    c("search-response-close-without-current", commands=(
            "open http://127.0.0.1:18080/\ncd collection\n"
            "search author = Alice\nquit\n"
        ), setup=search_response_close_without_current_setup,
           outcome_checks=(search_outcome_check,)),
    c("search-prop-outside-response", commands=(
            "open http://127.0.0.1:18080/\ncd collection\n"
            "search author = Alice\nquit\n"
        ), setup=search_prop_outside_response_setup,
           outcome_checks=(search_outcome_check,)),
    c("search-malformed-response", commands=(
            "open http://127.0.0.1:18080/\ncd collection\n"
            "search author = Alice\nquit\n"
        ), setup=search_malformed_response_setup,
           outcome_checks=(search_outcome_check,)),
    c("search-invalid-grammar", commands=(
            "open http://127.0.0.1:18080/\ncd collection\n"
            "search getcontentlength =\n"
            "search author like\n"
            "search getcontentlength < 100 and\n"
            "search (author = Alice\n"
            "search not\nsearch (\n"
            "search (author = Alice) or\n"
            "search contains\n"
            'search author = "Alice \\\\"\n'
            'search author like "Alice \\\\"\n'
            'search contains "Alice \\\\"\n'
            "search getcontentlength ? 1\n"
            "search author = Alice unexpected\nquit\n"
        ), setup=search_setup, outcome_checks=(search_outcome_check,)),
    c("search-errors", commands=(
            "open http://127.0.0.1:18080/\ncd collection\n"
            "rmcol .\nsearch getcontentlength < 100\nquit\n"
        ), outcome_checks=(search_errors_check,)),
    c("version-prop-close-without-current", commands=(
            "open http://127.0.0.1:18080/\ncd collection\n"
            "history readme.txt\nquit\n"
        ), setup=version_prop_close_without_current_setup,
           outcome_checks=(version_malformed_report_check,)),
    c("version-prop-outside-response", commands=(
            "open http://127.0.0.1:18080/\ncd collection\n"
            "history readme.txt\nquit\n"
        ), setup=version_prop_outside_response_setup,
           outcome_checks=(version_malformed_report_check,)),
    c("version-href-outside-response", commands=(
            "open http://127.0.0.1:18080/\ncd collection\n"
            "history readme.txt\nquit\n"
        ), setup=version_href_outside_response_setup,
           outcome_checks=(version_malformed_report_check,)),
    c("version-malformed-report", commands=(
            "open http://127.0.0.1:18080/\ncd collection\n"
            "history readme.txt\nquit\n"
        ), setup=version_malformed_report_setup,
           outcome_checks=(version_malformed_report_check,)),
    c("version-commands", commands=(
            "open http://127.0.0.1:18080/\ncd collection\n"
            "version readme.txt\ncheckout readme.txt\nls .\n"
            "put version-two.txt readme.txt\ncheckin readme.txt\n"
            "history readme.txt\ncheckout readme.txt\n"
            "put discarded.txt readme.txt\nuncheckout readme.txt\n"
            "label readme.txt set release-1\n"
            "label readme.txt add stable\n"
            "label readme.txt remove stable\n"
            "label readme.txt invalid ignored\n"
            "history readme.txt\nquit\n"
        ), setup=versioning_setup, outcome_checks=(versioning_check,),
           terminal_normalizations=(PROGRESS_NORMALIZATION,)),
    c("version-errors", commands=(
            "open http://127.0.0.1:18080/\ncd collection\n"
            "version absent.txt\ncheckout absent.txt\ncheckin absent.txt\n"
            "uncheckout absent.txt\nhistory absent.txt\n"
            "label absent.txt set release-1\n"
            "history readme.txt\ncheckout readme.txt\n"
            "checkin readme.txt\nuncheckout readme.txt\n"
            "label readme.txt set release-1\n"
            "label readme.txt invalid release-1\nquit\n"
        ), setup=versioning_errors_setup,
           outcome_checks=(versioning_errors_check,)),
    c("version-unsupported", commands=(
            "open http://127.0.0.1:18080/\ncd collection\n"
            "version readme.txt\ncheckout readme.txt\n"
            "checkin readme.txt\nuncheckout readme.txt\n"
            "history readme.txt\nlabel readme.txt set release-1\nquit\n"
        ), setup=versioning_unsupported_setup,
           outcome_checks=(versioning_unsupported_check,)),
    c("logout", commands=(
            "open http://127.0.0.1:18080/\ncd collection\n"
            "logout\nls\nquit\n"
        ), setup=logout_setup, outcome_checks=(logout_check,))
    )
)

CASES = CASES + ADDED_CASES
