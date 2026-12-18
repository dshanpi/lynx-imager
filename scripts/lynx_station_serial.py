"""Use a normal running LYNX desktop's authenticated loopback MCP; never launch or edit it."""
from __future__ import annotations

import json
import re

from lynx_ui_test import LocalMCP, UIError


class StationSerial(LocalMCP):
    """Narrow local UI test client. Never grant permissions, operate UARTs or flash."""

    client_name = "lynx-station-serial"

    def __init__(self, endpoint: str, token: str):
        super().__init__(endpoint, token)
        self._tools = frozenset({"lynx_ports", "lynx_serial_ports", "lynx_bind_serial"})
        if not self._tools.issubset(self.tools()):
            raise UIError("SERIAL_TOOLS_UNAVAILABLE")

    def _data(self, name: str, **args) -> dict:
        reply = self.call(name, **args)
        text = reply["content"][0]["text"]
        if reply.get("isError"):
            code = re.search(r"\b(?:SERIAL_[A-Z_]+|HARDWARE_TASK_ACTIVE)\b", text)
            raise UIError(code[0] if code else "SERIAL_REQUEST_FAILED")
        return json.loads(text)

    def ports(self) -> dict:
        return self._data("lynx_ports")["ports"]

    def inspect(self, *, port: str, product: str, board: str) -> dict:
        return self._data("lynx_serial_ports", port=port, product=product, board=board)

    def bind(self, snapshot: dict, *, expected: str | None, serial: str, save: bool = False) -> dict:
        """Pin the caller's expected old port and the exact discovery snapshot. Never retry writes."""
        old = snapshot["serial"]
        if (old["port"] if old is not None else None) != expected:
            raise UIError("SERIAL_STALE")
        matches = [d for d in snapshot["candidates"] if d["port"] == serial]
        if not matches:
            raise UIError("SERIAL_OFFLINE")
        if len(matches) != 1 or matches[0]["ambiguous"]:
            raise UIError("SERIAL_AMBIGUOUS")
        if save is not True and save is not False:
            raise UIError("SERIAL_INVALID_SAVE_FLAG")
        return self._data("lynx_bind_serial", target=snapshot["target"],
                          physical=snapshot["physical"], expectedBindingId=snapshot["bindingId"],
                          serial=serial, deviceId=matches[0]["deviceId"], checkOnly=not save)
