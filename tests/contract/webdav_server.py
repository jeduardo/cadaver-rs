"""Deterministic in-process WebDAV fixture for CLI contract tests."""

from dataclasses import dataclass, replace
from http.server import BaseHTTPRequestHandler, HTTPServer
import base64
import copy
import threading
from urllib.parse import quote, unquote, urlsplit


@dataclass(frozen=True)
class ResourceState:
    path: str
    is_collection: bool
    content: bytes
    modified: str
    properties: dict[str, str]
    lock_token: str | None
    versions: tuple[bytes, ...]
    labels: tuple[str, ...]


class WebDAVServer:
    FIXED_TIME = "Tue, 01 Jan 2019 00:00:00 GMT"

    def __init__(self):
        self._lock = threading.RLock()
        self._auth = None
        self._reset_state()
        owner = self

        class Handler(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"
            def log_message(self, *_args):
                pass
            def date_time_string(self, timestamp=None):
                return owner.FIXED_TIME
            def do_OPTIONS(self):
                self._respond(200, b"", {
                    "Allow": (
                        "OPTIONS, GET, HEAD, PUT, DELETE, MKCOL, "
                        "PROPFIND, MOVE, COPY"
                    ),
                    "DAV": "1",
                })
            def do_HEAD(self): self._serve_read(head=True)
            def do_GET(self): self._serve_read()
            def do_PUT(self):
                path = self._path()
                length = int(self.headers.get("Content-Length", "0"))
                data = self.rfile.read(length)
                with owner._lock:
                    if not owner._authorized(self): return
                    parent = path.rsplit("/", 1)[0] + "/"
                    if path not in owner._resources and parent not in owner._resources:
                        return self._respond(409, b"Conflict")
                    existed = path in owner._resources
                    owner._resources[path] = ResourceState(path, False, data, owner.FIXED_TIME, {}, None, (), ())
                self._respond(204 if existed else 201, b"")
            def do_MKCOL(self):
                path = self._path().rstrip("/") + "/"
                with owner._lock:
                    if not owner._authorized(self): return
                    if path in owner._resources: return self._respond(405, b"Method Not Allowed")
                    if not any(p.endswith("/") and path.startswith(p) for p in owner._resources): return self._respond(409, b"Conflict")
                    owner._resources[path] = ResourceState(path, True, b"", owner.FIXED_TIME, {}, None, (), ())
                self._respond(201, b"")
            def do_DELETE(self):
                path = self._path()
                with owner._lock:
                    if not owner._authorized(self): return
                    if path not in owner._resources: return self._respond(404, b"Not Found")
                    prefix = path if path.endswith("/") else path + "/"
                    for resource_path in list(owner._resources):
                        if resource_path == path or resource_path == prefix or resource_path.startswith(prefix):
                            del owner._resources[resource_path]
                self._respond(204, b"")
            def do_PROPFIND(self):
                path = self._path()
                body_length = int(self.headers.get("Content-Length", "0"))
                if body_length:
                    self.rfile.read(body_length)
                with owner._lock:
                    if not owner._authorized(self): return
                    target = path.rstrip("/") + "/" if path.rstrip("/") + "/" in owner._resources else path
                    if target not in owner._resources: return self._respond(404, b"Not Found")
                    names = [
                        resource_path for resource_path in owner._resources
                        if resource_path == target or (
                            self.headers.get("Depth", "0") != "0"
                            and resource_path.startswith(target.rstrip("/") + "/")
                        )
                    ]
                    xml = "<?xml version='1.0'?><D:multistatus xmlns:D='DAV:'>"
                    for name in names:
                        resource = owner._resources[name]
                        collection = resource.is_collection
                        resource_type = "<D:collection/>" if collection else ""
                        xml += (
                            "<D:response><D:href>" + quote(name, safe="/") + "</D:href>"
                            "<D:propstat><D:prop><D:resourcetype>" +
                            resource_type + "</D:resourcetype>"
                            "<D:getcontentlength>" + str(len(resource.content)) +
                            "</D:getcontentlength><D:getlastmodified>" +
                            resource.modified + "</D:getlastmodified></D:prop>"
                            "<D:status>HTTP/1.1 200 OK</D:status>"
                            "</D:propstat></D:response>"
                        )
                    xml += "</D:multistatus>"
                self._respond(207, xml.encode(), {"Content-Type": "application/xml; charset=utf-8"})
            def do_MOVE(self): self._transfer(move=True)
            def do_COPY(self): self._transfer(move=False)
            def _transfer(self, move):
                src = self._path()
                dest = urlsplit(self.headers.get("Destination", "")).path
                with owner._lock:
                    if not owner._authorized(self): return
                    source = src if src in owner._resources else src.rstrip("/") + "/"
                    if source not in owner._resources: return self._respond(404, b"Not Found")
                    if not dest: return self._respond(400, b"Bad Request")
                    if owner._resources[source].is_collection:
                        source_prefix = source.rstrip("/") + "/"
                        destination = dest.rstrip("/") + "/"
                        selected = [p for p in owner._resources if p == source or p.startswith(source_prefix)]
                        for old_path in selected:
                            new_path = destination + old_path[len(source_prefix):] if old_path != source else destination
                            owner._resources[new_path] = replace(owner._resources[old_path], path=new_path)
                        if move:
                            for old_path in selected:
                                del owner._resources[old_path]
                    else:
                        destination = dest
                        owner._resources[destination] = replace(owner._resources[source], path=destination)
                        if move: del owner._resources[source]
                self._respond(201, b"")
            def _serve_read(self, head=False):
                path = self._path()
                with owner._lock:
                    if not owner._authorized(self): return
                    resource = owner._resources.get(path)
                    if not resource or resource.is_collection: return self._respond(404, b"Not Found")
                    content = resource.content
                status = 200
                headers = {
                    "Content-Length": str(len(content)),
                    "Last-Modified": owner.FIXED_TIME,
                    "Accept-Ranges": "bytes",
                }
                range_header = self.headers.get("Range")
                if (range_header and range_header.startswith("bytes=")
                        and "," not in range_header):
                    first, separator, last = range_header[6:].partition("-")
                    if (separator and first.isdigit()
                            and (not last or last.isdigit())):
                        start = int(first)
                        end = (min(int(last), len(content) - 1)
                               if last else len(content) - 1)
                        if start < len(content) and end >= start:
                            content = content[start:end + 1]
                            status = 206
                            headers["Content-Range"] = (
                                "bytes %d-%d/%d" % (
                                    start, end, len(resource.content)
                                )
                            )
                            headers["Content-Length"] = str(len(content))
                self._respond(status, b"" if head else content, headers)
            def _path(self):
                return unquote(urlsplit(self.path).path)
            def _respond(self, status, body, headers=None):
                self.send_response(status)
                for key, value in (headers or {}).items(): self.send_header(key, value)
                if not any(key.lower() == "content-length" for key in (headers or {})):
                    self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                if body: self.wfile.write(body)
            def _auth_check(self):
                return owner._authorized(self)

        self._handler = Handler
        self._httpd = None
        self._thread = None

    def _reset_state(self):
        self._authenticated_request_count = 0
        self._resources = {
            "/": ResourceState("/", True, b"", self.FIXED_TIME, {}, None, (), ()),
            "/collection/": ResourceState("/collection/", True, b"", self.FIXED_TIME, {}, None, (), ()),
            "/collection/readme.txt": ResourceState("/collection/readme.txt", False, b"Hello, WebDAV!\n", self.FIXED_TIME, {}, None, (), ()),
        }

    def _authorized(self, handler):
        if self._auth is None:
            return True
        supplied = handler.headers.get("Authorization", "")
        expected = "Basic " + base64.b64encode(":".join(self._auth).encode()).decode()
        if supplied == expected:
            self._authenticated_request_count += 1
            return True
        handler.send_response(401)
        handler.send_header("WWW-Authenticate", 'Basic realm="WebDAV"')
        handler.send_header("Content-Length", "0")
        handler.end_headers()
        return False

    def require_auth(self, username, password):
        self._auth = (username, password)

    def __enter__(self):
        self.start()
        return self

    def __exit__(self, exc_type, exc_value, traceback):
        self.close()
        return False

    def start(self):
        if self._httpd is not None:
            return
        self._httpd = HTTPServer(("127.0.0.1", 0), self._handler)
        self._thread = threading.Thread(target=self._httpd.serve_forever, daemon=True)
        self._thread.start()

    @property
    def port(self):
        if self._httpd is None:
            raise RuntimeError("WebDAV fixture is not running")
        return self._httpd.server_address[1]

    @property
    def url(self):
        return f"http://127.0.0.1:{self.port}/"

    def reset(self):
        with self._lock:
            self._reset_state()
            self._auth = None

    @property
    def authenticated_request_count(self):
        with self._lock:
            return self._authenticated_request_count

    def snapshot(self):
        with self._lock:
            return copy.deepcopy(self._resources)

    def close(self):
        if self._httpd is not None:
            self._httpd.shutdown()
            self._httpd.server_close()
            self._thread.join(timeout=3)
            self._httpd = self._thread = None
