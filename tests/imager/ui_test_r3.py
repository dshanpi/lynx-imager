"""Real hidden WebView2 + real MCP. No hardware, no saved profile. Python 3.10+."""
import http.client
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from urllib.parse import urlsplit

HERE = Path(__file__).resolve().parent
if not (HERE / "lynx_ui_test.py").exists():
    sys.path.insert(0, str(HERE.parents[1] / "scripts"))
from lynx_ui_test import EXE, TOOLS, LynxUI, UIError, dispose_profile

BINARY = Path(sys.argv.pop(1)).resolve() if len(sys.argv) > 1 and not sys.argv[1].startswith("-") else HERE / EXE


def unauthorized(endpoint, token=None):
    port = urlsplit(endpoint).port
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=4)
    conn.set_debuglevel(0)
    try:
        headers = {"Authorization": "Bearer " + token} if token else {}
        conn.request("POST", "/mcp", b"{}", headers)
        return conn.getresponse().status == 401
    finally:
        conn.close()


class R3(unittest.TestCase):
    def test_navigation_listener_auth_and_restart(self):
        with LynxUI(BINARY) as ui:
            self.assertEqual(ui.ready()["page"], "home")
            with self.assertRaisesRegex(UIError, "OPEN_MCP_FIRST"):
                ui.start_mcp()
            with self.assertRaisesRegex(UIError, "MCP_NOT_READY"):
                ui.connect()
            self.assertEqual(ui.open_mcp()["page"], "mcp")
            self.assertEqual(ui.state()["ports"], [])
            self.assertIsNone(ui.state()["endpoint"])
            started = ui.start_mcp()
            self.assertFalse(started["lan"] or started["busy"])
            self.assertTrue(started["endpoint"].startswith("http://127.0.0.1:"))
            self.assertEqual(started["endpoint"], ui.state()["endpoint"])
            self.assertEqual(started["endpoint"], ui.start_mcp()["endpoint"])
            self.assertTrue(unauthorized(started["endpoint"]))
            with ui.connect() as mcp:
                self.assertEqual(mcp.tools(), TOOLS)
                self.assertTrue('token' not in json.dumps(ui.state()))
                self.assertTrue(mcp._token not in json.dumps(ui.state()))
                self.assertEqual(mcp.endpoint, started["endpoint"])
                old = mcp._token
                result = mcp.call("lynx_ports")
                self.assertFalse(result.get("isError"))
                self.assertEqual(json.loads(result["content"][0]["text"])["ports"], {})
                with self.assertRaisesRegex(UIError, "TOOL_NOT_ALLOWED"):
                    mcp.call("not_an_allowed_tool")
            self.assertIsNone(ui.stop_mcp()["endpoint"])
            self.assertIsNone(ui.stop_mcp()["endpoint"])
            with self.assertRaisesRegex(UIError, "MCP_NOT_READY"):
                ui.connect()
            again = ui.start_mcp()
            self.assertTrue(unauthorized(again["endpoint"], old))
            with ui.connect() as new:
                self.assertTrue(old != new._token)
            ui.stop_mcp()
        self.assertEqual(ui._child.returncode, 0)
        self.assertFalse(Path(ui._temp.name).exists())

    def test_parallel_instances_disjoint_credentials_and_cleanup(self):
        with LynxUI(BINARY) as a:
            a.open_mcp()
            first = a.start_mcp()["endpoint"]
            with LynxUI(BINARY) as b:
                b.open_mcp()
                second = b.start_mcp()["endpoint"]
                self.assertNotEqual(first, second)
                with a.connect() as client:
                    self.assertTrue(unauthorized(second, client._token))
            self.assertEqual(a.state()["endpoint"], first)
            with a.connect() as client:
                self.assertEqual(client.tools(), TOOLS)
            a.stop_mcp()

    def test_fail_closed_and_eof(self):
        for args in [[], ["--lynx-ui-test=any-path"]]:
            p = subprocess.run([str(BINARY), *args], input=b"", stdout=subprocess.PIPE,
                               stderr=subprocess.DEVNULL, timeout=12)
            self.assertEqual(p.returncode, 64)
        p = subprocess.run([str(BINARY), "--lynx-ui-test=empty"], input=b"",
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=12)
        self.assertEqual(p.returncode, 64)
        commands = [{"id": 1, "cmd": "eval"}, {"id": 2, "cmd": "open_mcp"},
                    {"id": 3, "cmd": "start_mcp", "port": 8766},
                    {"id": 4, "cmd": "start_mcp"}, {"id": 4, "cmd": "credentials"}]
        temp = tempfile.TemporaryDirectory(prefix="lynx-ui-parent-")
        try:
            proc = subprocess.run([str(BINARY), "--lynx-ui-test=empty"],
                                  input=b"".join(json.dumps(c).encode()+b"\n" for c in commands),
                                  env=dict(os.environ, TEMP=temp.name, TMP=temp.name),
                                  stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=50)
        finally:
            dispose_profile(temp)
        self.assertEqual(proc.returncode, 0)
        rows = [json.loads(line) for line in proc.stdout.splitlines()]
        self.assertEqual([r.get("ok") for r in rows], [False, True, False, True, False])
        self.assertTrue(all("credentials" not in r for r in rows))
        self.assertTrue(rows[3]["ui"]["endpoint"].startswith("http://127.0.0.1:"))


if __name__ == "__main__":
    unittest.main(verbosity=2)
