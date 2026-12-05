import json
import tempfile
import threading
import unittest
import urllib.error
import urllib.request
from functools import partial
from http.server import ThreadingHTTPServer
from pathlib import Path

import server


def body(**overrides):
    b = {
        "version": 1,
        "label": "human",
        "tool": "mouse",
        "participant": "p-01",
        "truncated": False,
        "records": [[0, 1, 1, 8000, 1.5, 2, 0], [1, 9000, 0, 3]],
    }
    b.update(overrides)
    return b


class ValidateTest(unittest.TestCase):
    def test_accepts_valid_session_and_assigns_server_fields(self):
        s = server.validate_session(body(session_id="client-chosen"))
        self.assertNotEqual(s["session_id"], "client-chosen")
        self.assertIn("collected_at", s)
        self.assertEqual(s["records"][1], [1, 9000, 0, 3])

    def test_rejects_bad_fields(self):
        bad = [
            body(version=2),
            body(label="bot"),
            body(tool="x" * 101),
            body(participant="../etc"),
            body(truncated="no"),
            body(records=[]),
            body(records=[[0, 1, 1]]),
            body(records=[[2, 0, 0, 0]]),
            body(records=[[1, 0, True, 0]]),
            body(records=[[1, 0, float("nan"), 0]]),
            [],
        ]
        for b in bad:
            with self.subTest(b=str(b)[:60]):
                with self.assertRaises(ValueError):
                    server.validate_session(b)


class ServerTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        server.Handler.data_dir = Path(self.tmp.name)
        handler = partial(server.Handler, directory=str(server.HERE))
        self.httpd = ThreadingHTTPServer(("127.0.0.1", 0), handler)
        self.httpd.RequestHandlerClass.log_message = lambda *a: None
        threading.Thread(target=self.httpd.serve_forever, daemon=True).start()
        self.base = f"http://127.0.0.1:{self.httpd.server_address[1]}"

    def tearDown(self):
        self.httpd.shutdown()
        self.httpd.server_close()
        self.tmp.cleanup()

    def post(self, payload: bytes):
        req = urllib.request.Request(
            self.base + "/api/sessions", data=payload, headers={"Content-Type": "application/json"}
        )
        try:
            with urllib.request.urlopen(req) as res:
                return res.status, json.load(res)
        except urllib.error.HTTPError as err:
            return err.code, json.load(err)

    def test_saves_session_file(self):
        status, res = self.post(json.dumps(body()).encode())
        self.assertEqual(status, 201)
        files = list(Path(self.tmp.name).rglob("*.json"))
        self.assertEqual(len(files), 1)
        saved = json.loads(files[0].read_text())
        self.assertEqual(saved["session_id"], res["session_id"])
        self.assertEqual(saved["label"], "human")

    def test_rejects_invalid_json_without_writing(self):
        status, _ = self.post(b"{not json")
        self.assertEqual(status, 400)
        self.assertEqual(list(Path(self.tmp.name).rglob("*")), [])

    def test_serves_static_testbed(self):
        with urllib.request.urlopen(self.base + "/index.html") as res:
            self.assertEqual(res.status, 200)
            self.assertEqual(res.headers["Cache-Control"], "no-store")


if __name__ == "__main__":
    unittest.main()
