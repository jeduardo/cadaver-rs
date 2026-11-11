import http.client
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
        connection = http.client.HTTPConnection("127.0.0.1", 18080, timeout=3)
        connection.request(method, path, body=body, headers=headers or {})
        response = connection.getresponse()
        result = response.status, response.read(), dict(response.getheaders())
        connection.close()
        return result

    def test_reset_has_deterministic_resources(self):
        state = self.server.snapshot()
        self.assertEqual(set(state), {"/", "/collection/", "/collection/readme.txt"})
        self.assertTrue(state["/"].is_collection)
        self.assertTrue(state["/collection/"].is_collection)
        self.assertEqual(state["/collection/readme.txt"].content, b"Hello, WebDAV!\n")
        self.assertEqual(len({resource.modified for resource in state.values()}), 1)

    def test_options_head_get_and_put(self):
        status, _, headers = self.request("OPTIONS", "/")
        self.assertEqual(status, 200)
        self.assertIn("PUT", headers["Allow"])
        status, body, headers = self.request("HEAD", "/collection/readme.txt")
        self.assertEqual(status, 200)
        self.assertEqual(body, b"")
        self.assertGreater(int(headers["Content-Length"]), 0)
        status, body, _ = self.request("GET", "/collection/readme.txt")
        self.assertEqual((status, body), (200, b"Hello, WebDAV!\n"))
        self.assertEqual(self.request("PUT", "/collection/readme.txt", b"updated")[0], 204)
        self.assertEqual(self.server.snapshot()["/collection/readme.txt"].content, b"updated")

    def test_propfind_mkcol_delete_move_and_copy(self):
        status, body, _ = self.request("PROPFIND", "/", headers={"Depth": "1"})
        self.assertEqual(status, 207)
        ET.fromstring(body)
        self.assertEqual(self.request("MKCOL", "/new/")[0], 201)
        self.assertEqual(self.request("MOVE", "/collection/readme.txt", headers={"Destination": "http://127.0.0.1:18080/collection/moved.txt"})[0], 201)
        self.assertIn("/collection/moved.txt", self.server.snapshot())
        self.assertEqual(self.request("COPY", "/collection/moved.txt", headers={"Destination": "http://127.0.0.1:18080/collection/copy.txt"})[0], 201)
        self.assertEqual(self.server.snapshot()["/collection/copy.txt"].content, b"Hello, WebDAV!\n")
        self.assertEqual(self.request("DELETE", "/collection/copy.txt")[0], 204)
        self.assertNotIn("/collection/copy.txt", self.server.snapshot())

    def test_failures_do_not_change_state_and_auth_is_supported(self):
        before = self.server.snapshot()
        self.assertEqual(self.request("GET", "/missing")[0], 404)
        self.assertEqual(self.request("PUT", "/missing/child", b"x")[0], 409)
        self.assertEqual(self.server.snapshot(), before)
        self.server.require_auth("user", "secret")
        self.assertEqual(self.request("GET", "/collection/readme.txt")[0], 401)
        self.assertEqual(self.request("GET", "/collection/readme.txt", headers={"Authorization": "Basic dXNlcjpzZWNyZXQ="})[0], 200)
        self.assertEqual(self.server.snapshot(), before)


if __name__ == "__main__":
    unittest.main()
