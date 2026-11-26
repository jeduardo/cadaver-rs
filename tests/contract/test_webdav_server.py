import http.client
from dataclasses import replace
from http.server import ThreadingHTTPServer
from pathlib import Path
import socket
import ssl
import threading
import unittest
import xml.etree.ElementTree as ET

from webdav_server import WebDAVServer


class WebDAVServerTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.server = WebDAVServer()
        cls.server.start()

    @classmethod
    def tearDownClass(cls):
        cls.server.close()

    def setUp(self):
        self.server.reset()

    def request(self, method, path, body=None, headers=None):
        connection = http.client.HTTPConnection(
            "127.0.0.1", self.server.port, timeout=3
        )
        connection.request(method, path, body=body, headers=headers or {})
        response = connection.getresponse()
        result = response.status, response.read(), dict(response.getheaders())
        connection.close()
        return result

    def test_server_uses_an_available_loopback_port(self):
        self.assertNotEqual(self.server.port, 18080)
        self.assertEqual(self.request("GET", "/collection/readme.txt")[0], 200)

    def test_reset_has_deterministic_resources(self):
        state = self.server.snapshot()
        self.assertEqual(set(state), {"/", "/collection/", "/collection/readme.txt"})
        self.assertTrue(state["/"].is_collection)
        self.assertTrue(state["/collection/"].is_collection)
        self.assertEqual(state["/collection/readme.txt"].content, b"Hello, WebDAV!\n")
        self.assertEqual(len({resource.modified for resource in state.values()}), 1)

    def test_response_date_is_fixed(self):
        status, _, headers = self.request("HEAD", "/collection/readme.txt")
        self.assertEqual(status, 200)
        self.assertEqual(headers["Date"], self.server.FIXED_TIME)

    def test_get_byte_range_returns_fixed_partial_content(self):
        status, body, headers = self.request(
            "GET", "/collection/readme.txt", headers={"Range": "bytes=7-11"}
        )
        self.assertEqual(status, 206)
        self.assertEqual(body, b"WebDA")
        self.assertEqual(headers["Content-Range"], "bytes 7-11/15")
        self.assertEqual(headers["Content-Length"], "5")

    def test_options_head_get_and_put(self):
        status, _, headers = self.request("OPTIONS", "/")
        self.assertEqual(status, 200)
        self.assertIn("PUT", headers["Allow"])
        self.assertIn("1", headers["DAV"])
        status, body, headers = self.request("HEAD", "/collection/readme.txt")
        self.assertEqual(status, 200)
        self.assertEqual(body, b"")
        self.assertGreater(int(headers["Content-Length"]), 0)
        status, body, _ = self.request("GET", "/collection/readme.txt")
        self.assertEqual((status, body), (200, b"Hello, WebDAV!\n"))
        self.assertEqual(self.request("PUT", "/collection/readme.txt", b"updated")[0], 204)
        self.assertEqual(self.server.snapshot()["/collection/readme.txt"].content, b"updated")

    def test_recursive_collection_delete_move_and_copy(self):
        state = self.server.snapshot()
        original = state["/collection/readme.txt"]
        original_dir = state["/collection/"]
        original = type(original)(original.path, original.is_collection, original.content,
                                  original.modified, {"color": "blue"}, "opaquelocktoken:1",
                                  (b"v1",), ("release",))
        original_dir = type(original_dir)(original_dir.path, original_dir.is_collection, b"",
                                          original_dir.modified, {"owner": "test"}, None,
                                          (b"dir-v1",), ("dir-label",))
        with self.server._lock:
            self.server._resources[original.path] = original
            self.server._resources[original_dir.path] = original_dir
        self.assertEqual(
            self.request(
                "COPY", "/collection/",
                headers={"Destination": f"{self.server.url}copied/"},
            )[0],
            201,
        )
        copied = self.server.snapshot()
        self.assertEqual(copied["/copied/"], type(original_dir)("/copied/", True, b"", original_dir.modified, original_dir.properties, original_dir.lock_token, original_dir.versions, original_dir.labels))
        self.assertEqual(copied["/copied/readme.txt"], type(original)("/copied/readme.txt", False, original.content, original.modified, original.properties, original.lock_token, original.versions, original.labels))
        self.assertEqual(
            self.request(
                "MOVE", "/copied/",
                headers={"Destination": f"{self.server.url}moved/"},
            )[0],
            201,
        )
        moved = self.server.snapshot()
        self.assertNotIn("/copied/", moved)
        self.assertNotIn("/copied/readme.txt", moved)
        self.assertEqual(moved["/moved/"], replace(original_dir, path="/moved/"))
        self.assertEqual(moved["/moved/readme.txt"], replace(original, path="/moved/readme.txt"))
        self.assertEqual(self.request("DELETE", "/moved/")[0], 204)
        self.assertNotIn("/moved/", self.server.snapshot())
        self.assertNotIn("/moved/readme.txt", self.server.snapshot())

    def test_exceptional_context_exit_closes_server(self):
        server = WebDAVServer()
        with self.assertRaisesRegex(ValueError, "expected"):
            with server:
                port = server.port
                raise ValueError("expected")
        connection = socket.socket()
        try:
            connection.settimeout(1)
            self.assertNotEqual(connection.connect_ex(("127.0.0.1", port)), 0)
        finally:
            connection.close()

    def test_server_uses_a_short_shutdown_poll_interval(self):
        from unittest.mock import patch

        intervals = []
        original = ThreadingHTTPServer.serve_forever

        def serve_forever(server, poll_interval=0.5):
            intervals.append(poll_interval)
            return original(server, poll_interval=poll_interval)

        with patch.object(ThreadingHTTPServer, "serve_forever", serve_forever):
            server = WebDAVServer()
            server.start()
            server.close()

        self.assertEqual(intervals, [0.01])

    def test_close_does_not_wait_for_an_idle_keepalive_connection(self):
        server = WebDAVServer()
        server.start()
        connection = http.client.HTTPConnection(
            "127.0.0.1", server.port, timeout=3
        )
        close_thread = None
        try:
            connection.request("OPTIONS", "/")
            response = connection.getresponse()
            self.assertEqual(response.status, 200)
            response.read()

            close_thread = threading.Thread(target=server.close)
            close_thread.start()
            close_thread.join(timeout=2)
            close_is_blocked = close_thread.is_alive()
        finally:
            connection.close()
            if close_thread is not None:
                close_thread.join(timeout=3)

        self.assertFalse(
            close_is_blocked,
            "server.close waited for the idle keep-alive connection",
        )

    def test_propfind_consumes_body_before_keepalive_request(self):
        connection = http.client.HTTPConnection(
            "127.0.0.1", self.server.port, timeout=3
        )
        try:
            connection.request(
                "PROPFIND", "/", body=b"<D:propfind xmlns:D='DAV:'/>",
                headers={"Depth": "0"},
            )
            response = connection.getresponse()
            self.assertEqual(response.status, 207)
            response.read()
            connection.request("OPTIONS", "/")
            response = connection.getresponse()
            self.assertEqual(response.status, 200)
            response.read()
        finally:
            connection.close()

    def test_propfind_slashless_collection_path_returns_collection(self):
        self.assertEqual(self.request("MKCOL", "/collection/made/")[0], 201)
        status, body, _ = self.request(
            "PROPFIND", "/collection/made", headers={"Depth": "0"}
        )
        self.assertEqual(status, 207)
        root = ET.fromstring(body)
        self.assertEqual(
            [element.text for element in root.findall(".//{DAV:}href")],
            ["/collection/made/"],
        )
        self.assertIsNotNone(root.find(".//{DAV:}collection"))

    def test_propfind_percent_encodes_href_paths(self):
        with self.server._lock:
            resource = self.server._resources.pop(
                "/collection/readme.txt"
            )
            self.server._resources[
                "/collection/name with space-☃.txt"
            ] = replace(resource, path="/collection/name with space-☃.txt")
        status, body, _ = self.request(
            "PROPFIND", "/collection/", headers={"Depth": "1"}
        )
        self.assertEqual(status, 207)
        root = ET.fromstring(body)
        hrefs = [element.text for element in root.findall(".//{DAV:}href")]
        self.assertIn(
            "/collection/name%20with%20space-%E2%98%83.txt", hrefs
        )

    def test_propfind_reports_content_length_and_last_modified(self):
        status, body, _ = self.request(
            "PROPFIND", "/collection/readme.txt", headers={"Depth": "0"}
        )
        self.assertEqual(status, 207)
        root = ET.fromstring(body)
        ns = {"D": "DAV:"}
        prop = root.find(".//D:prop", ns)
        self.assertEqual(prop.findtext("D:getcontentlength", namespaces=ns), "15")
        self.assertEqual(
            prop.findtext("D:getlastmodified", namespaces=ns),
            self.server.FIXED_TIME,
        )

    def test_propfind_mkcol_delete_move_and_copy(self):
        status, body, _ = self.request("PROPFIND", "/", headers={"Depth": "1"})
        self.assertEqual(status, 207)
        self.assertIn(b"<D:collection/>", body)
        ET.fromstring(body)
        self.assertEqual(self.request("MKCOL", "/new/")[0], 201)
        self.assertEqual(
            self.request(
                "MOVE", "/collection/readme.txt",
                headers={
                    "Destination": (
                        f"{self.server.url}collection/" "moved.txt"
                    ),
                },
            )[0],
            201,
        )
        self.assertIn("/collection/moved.txt", self.server.snapshot())
        self.assertEqual(
            self.request(
                "COPY", "/collection/moved.txt",
                headers={
                    "Destination": (
                        f"{self.server.url}collection/" "copy.txt"
                    ),
                },
            )[0],
            201,
        )
        self.assertEqual(
            self.server.snapshot()["/collection/copy.txt"].content,
            b"Hello, WebDAV!\n",
        )
        self.assertEqual(self.request("DELETE", "/collection/copy.txt")[0], 204)
        self.assertNotIn("/collection/copy.txt", self.server.snapshot())

    def test_copy_and_move_preserve_bytes_and_update_resources(self):
        self.assertEqual(self.request(
            "COPY", "/collection/readme.txt",
            headers={"Destination": f"{self.server.url}copied.txt"},
        )[0], 201)
        self.assertEqual(
            self.server.snapshot()["/copied.txt"].content,
            b"Hello, WebDAV!\n",
        )
        self.assertEqual(self.request(
            "MOVE", "/copied.txt",
            headers={"Destination": f"{self.server.url}moved.txt"},
        )[0], 201)
        state = self.server.snapshot()
        self.assertNotIn("/copied.txt", state)
        self.assertEqual(state["/moved.txt"].content, b"Hello, WebDAV!\n")

    def test_tls_server_serves_webdav_requests(self):
        tls_server = WebDAVServer()
        certificate_dir = Path(__file__).with_name("fixtures") / "tls"
        try:
            tls_server.start(
                tls_certfile=(
                    certificate_dir / "server-wrong-identity.pem"
                ),
                tls_keyfile=(
                    certificate_dir / "server-wrong-identity.key"
                ),
            )
            connection = http.client.HTTPSConnection(
                "127.0.0.1", tls_server.port, timeout=3,
                context=ssl._create_unverified_context(),
            )
            try:
                connection.request("GET", "/collection/readme.txt")
                response = connection.getresponse()
                self.assertEqual(response.status, 200)
                self.assertEqual(
                    response.read(), b"Hello, WebDAV!" + bytes([10])
                )
            finally:
                connection.close()
        finally:
            tls_server.close()

    def test_search_can_return_a_configured_response(self):
        expected = b"<D:multistatus xmlns:D='DAV:'/>"
        self.server._search_response_body = expected
        request_body = (
            b"<D:searchrequest xmlns:D='DAV:'><D:basicsearch>"
            b"<D:from><D:scope><D:href>/</D:href><D:depth>1"
            b"</D:depth></D:scope></D:from>"
            b"</D:basicsearch></D:searchrequest>"
        )

        status, body, _ = self.request(
            "SEARCH", "/", request_body,
            {"Content-Type": "application/xml"},
        )

        self.assertEqual(status, 207)
        self.assertEqual(body, expected)

    def test_version_control_stores_the_first_version(self):
        status, _, _ = self.request(
            "VERSION-CONTROL", "/collection/readme.txt"
        )

        resource = self.server.snapshot()["/collection/readme.txt"]
        self.assertEqual(status, 200)
        self.assertEqual(
            resource.versions, (b"Hello, WebDAV!" + bytes([10]),)
        )
        self.assertIn("{DAV:}checked-in", resource.properties)

    def test_lock_request_stores_lock_token_and_owner(self):
        body = (
            b"<D:lockinfo xmlns:D='DAV:'><D:lockscope><D:exclusive/>"
            b"</D:lockscope><D:locktype><D:write/></D:locktype>"
            b"<D:owner>contract test</D:owner></D:lockinfo>"
        )
        status, _, headers = self.request(
            "LOCK", "/collection/readme.txt", body,
            {"Content-Type": "application/xml"},
        )

        resource = self.server.snapshot()["/collection/readme.txt"]
        self.assertEqual(status, 200)
        self.assertIsNotNone(resource.lock_token)
        self.assertEqual(resource.lock_owner, "contract test")
        self.assertEqual(headers["Lock-Token"], "<" + resource.lock_token + ">")

    def test_propfind_can_return_a_resource_failure_status(self):
        with self.server._lock:
            self.server._propfind_resource_statuses[
                "/collection/readme.txt"
            ] = 403

        status, body, _ = self.request(
            "PROPFIND", "/collection/", headers={"Depth": "1"}
        )
        root = ET.fromstring(body)
        target = next(
            response for response in root.findall(".//{DAV:}response")
            if response.findtext("{DAV:}href")
            == "/collection/readme.txt"
        )
        status_text = target.findtext("{DAV:}status")

        self.assertEqual(status, 207)
        self.assertEqual(status_text, "HTTP/1.1 403 Forbidden")

    def test_failures_do_not_change_state_and_auth_is_supported(self):
        before = self.server.snapshot()
        self.assertEqual(self.request("GET", "/missing")[0], 404)
        self.assertEqual(self.request("PUT", "/missing/child", b"x")[0], 409)
        self.assertEqual(self.server.snapshot(), before)
        self.server.require_auth("user", "secret")
        self.assertEqual(self.server.authenticated_request_count, 0)
        self.assertEqual(self.request("GET", "/collection/readme.txt")[0], 401)
        self.assertEqual(self.server.authenticated_request_count, 0)
        headers = {"Authorization": "Basic dXNlcjpzZWNyZXQ="}
        response = self.request(
            "GET", "/collection/readme.txt", headers=headers
        )
        self.assertEqual(response[0], 200)
        self.assertEqual(self.server.authenticated_request_count, 1)
        self.assertEqual(self.server.snapshot(), before)


if __name__ == "__main__":
    unittest.main()
