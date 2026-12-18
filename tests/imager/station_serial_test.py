"""Offline station serial client tests. No sockets, Tauri, USB or serial discovery."""
import json
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "scripts"))
from lynx_station_serial import StationSerial, UIError

TARGET = {"port": "bench", "product": "debug", "board": "board-id"}
SNAPSHOT = {"target": TARGET, "physical": "mock", "bindingId": "old",
            "serial": {"port": "COM14", "status": "offline"},
            "candidates": [{"port": "COM17", "deviceId": "mock-device", "ambiguous": False}]}


class StationSerialTests(unittest.TestCase):
    def setUp(self):
        rpc = patch.object(StationSerial, "_rpc")
        self.rpc = rpc.start()
        self.addCleanup(rpc.stop)
        self.rpc.side_effect = self.respond
        self.client = StationSerial("http://127.0.0.1:1/mcp", "fixture")

    def respond(self, method, args, notification=False):
        if notification:
            return None
        if method == "initialize":
            return {"protocolVersion": "2025-06-18"}
        if method == "tools/list":
            return {"tools": [{"name": n} for n in ("lynx_ports", "lynx_bind_serial", "lynx_serial_ports")]}
        self.assertEqual(method, "tools/call")
        data = {"lynx_ports": {"ports": {"bench": {"agentSerial": True}}},
                "lynx_serial_ports": SNAPSHOT,
                "lynx_bind_serial": {"changed": args["arguments"].get("checkOnly") is False}}
        return {"content": [{"text": json.dumps(data[args["name"]])}]}

    def test_snapshot_and_explicit_save(self):
        with self.client as client:
            self.assertTrue(client.ports()["bench"]["agentSerial"])
            view = client.inspect(**TARGET)
            self.assertFalse(client.bind(view, expected="COM14", serial="COM17")["changed"])
            self.assertTrue(client.bind(view, expected="COM14", serial="COM17", save=True)["changed"])
            self.rpc.assert_called_with("tools/call", {"name": "lynx_bind_serial", "arguments": {
                "target": TARGET, "physical": "mock", "serial": "COM17", "deviceId": "mock-device",
                "expectedBindingId": "old", "checkOnly": False}})

    def test_no_fallback_or_implicit_save(self):
        count = self.rpc.call_count
        for args in (dict(expected=None, serial="COM17"), dict(expected="COM14", serial="COM12"),
                     dict(expected="COM14", serial="COM17", save="false")):
            with self.assertRaises(UIError):
                self.client.bind(SNAPSHOT, **args)
        with self.assertRaisesRegex(UIError, "TOOL_NOT_ALLOWED"):
            self.client.call("lynx_flash")
        with self.assertRaisesRegex(UIError, "MCP_NOT_LOCAL"):
            StationSerial("http://example.invalid/mcp", "fixture")
        self.assertEqual(count, self.rpc.call_count)

    def test_old_server_and_rejection(self):
        with patch.object(StationSerial, "tools", return_value={"lynx_ports"}):
            with self.assertRaisesRegex(UIError, "SERIAL_TOOLS_UNAVAILABLE"):
                StationSerial("http://127.0.0.1:1/mcp", "fixture")
        self.rpc.side_effect = None
        self.rpc.return_value = {"isError": True, "content": [{"text": "SERIAL_BUSY · mock"}]}
        with self.assertRaisesRegex(UIError, "^SERIAL_BUSY$"):
            self.client.bind(SNAPSHOT, expected="COM14", serial="COM17", save=True)


if __name__ == "__main__":
    unittest.main()
