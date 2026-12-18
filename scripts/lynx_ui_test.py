"""Private Windows R3–R6 child-process client. Python 3.10+, no third-party packages."""
from __future__ import annotations

import argparse
import hashlib
import http.client
import json
import os
from pathlib import Path
import queue
import re
import subprocess
import tempfile
import threading
import time
from urllib.parse import urlsplit
from typing import Protocol

EXE = "lynx-imager-ui-r3.exe"
RAM_EXE = "lynx-imager-ui-r4.exe"
R5_EXE = "lynx-imager-ui-r5.exe"
R6_EXE = "lynx-imager-ui-r6.exe"
# Build-time pairing pin. Each package has the same pin as its Rust host.
PAIRING_SERIAL = "COM117"
TOOLS = {"lynx_ports", "lynx_detect", "lynx_inspect", "lynx_plan", "lynx_backup",
         "lynx_partition_cancel", "lynx_job"}
RAM_TOOLS = TOOLS | {"lynx_write", "lynx_verify", "lynx_restore"}


class UIError(RuntimeError):
    """Only controlled status codes, never raw pipe or HTTP data."""

    def __init__(self, code, ui=None):
        self.ui = ui
        super().__init__(code)


def dispose_profile(directory):
    # WebView2 can finish releasing profile files after the child has exited.
    for _ in range(80):
        try:
            directory.cleanup()
            return
        except OSError:
            time.sleep(0.1)
    raise UIError("UI_PROFILE_CLEANUP_FAILED")


class LinuxRO(Protocol):
    """A single, live, parent-authenticated A1. Never reconnect or substitute data."""
    def attest(self, challenge: str) -> dict: ...
    def read_at(self, offset: int, length: int) -> bytes: ...
    def close(self) -> None: ...


class LinuxRAM(LinuxRO, Protocol):
    """Authenticated RAM maintenance only. Never expose general-purpose device access."""
    def begin_write(self, permit: dict) -> bool: ...
    def write_at(self, offset: int, data: bytes) -> int: ...
    def flush(self) -> bool: ...
    def end_write(self) -> bool: ...


_PIPE_ENV = "LYNX_A1_RO_PIPES"
_RAM_ENV = "LYNX_A1_RAM_PIPES"
_ATTEST_FIELDS = set("challenge board chip serial_port boot_id cid_sha256 mbr_sha256 "
                     "device sector_size sectors read_only no_rw_mounts p3_unmounted no_swap".split())


def _send_frame(out, header, body=b""):
    for part in (json.dumps(header, separators=(",", ":"), allow_nan=False).encode() + b"\n", body):
        view = memoryview(part)
        while view:
            n = out.write(view)
            if not n:
                raise UIError("LINUX_RO_DISCONNECTED")
            view = view[n:]


def _hex(value, length=64):
    return (isinstance(value, str) and len(value) == length and value != "0" * length
            and re.fullmatch("[a-f0-9]+", value) is not None)


def _ram_proof(proof):
    boot = proof["boot_id"]
    if not (proof["board"] == "DshanPi-A1" and proof["chip"] == "RK3576"
            and proof["serial_port"] == PAIRING_SERIAL and proof["device"] == "/dev/mmcblk0"
            and type(proof["sectors"]) is int and proof["sectors"] == 122142720
            and type(proof["sector_size"]) is int and proof["sector_size"] == 512
            and type(proof["read_only"]) is bool and isinstance(boot, str)
            and list(map(len, boot.split("-"))) == [8, 4, 4, 4, 12] and _hex(boot.replace("-", ""), 32)
            and _hex(proof["cid_sha256"]) and _hex(proof["mbr_sha256"])
            and all(proof[k] is True for k in ("ram_root", "no_rw_mounts", "p3_unmounted", "no_swap"))):
        raise UIError("LINUX_RAM_UNSAFE")


class _WriteWindow:
    """A second independent range/order check on frames received from the child."""
    block = 524288
    layout = (("p2", 134217728, 2147483648), ("p1", 33554432, 67108864))

    def __init__(self):
        self.id = None
        self.remaining = []
        self.count = 0
        self.digest = hashlib.sha256()
        self.ended = False
        self.verify = None

    def readback(self, offset, data):
        # Between p2 and p1 the only data reads are the full p2 verification.
        if self.verify is None:
            return
        if (offset != self.verify["offset"] + self.count
                or self.count + len(data) > self.verify["length"]):
            raise UIError("LINUX_RAM_READBACK_ORDER")
        self.count += len(data)
        self.digest.update(data)
        if self.count == self.verify["length"]:
            if self.digest.hexdigest() != self.verify["sha256"]:
                raise UIError("LINUX_RAM_READBACK_DIGEST")
            self.verify, self.count, self.digest = None, 0, hashlib.sha256()

    def _begin(self, bridge, permit, pinned, permit_id):
        if (self.id is not None or not _hex(permit_id, 32) or not isinstance(permit, dict)
                or permit.keys() != {"version", "permit_id", "operation", "boot_id", "cid_sha256",
                                     "mbr_sha256", "backup_id", "plan_sha256", "ranges"}
                or type(permit["version"]) is not int or permit["version"] != 1
                or permit["permit_id"] != permit_id or not _hex(permit["backup_id"], 32)
                or not _hex(permit["plan_sha256"]) or permit["operation"] not in ("update", "restore")
                or any(permit[k] != pinned[k] for k in ("boot_id", "cid_sha256", "mbr_sha256"))):
            raise UIError("LINUX_RAM_PERMIT")
        ranges = permit["ranges"]
        allowed = (2,) if permit["operation"] == "update" else (1, 2)
        if type(ranges) is not list or len(ranges) not in allowed:
            raise UIError("LINUX_RAM_RANGE")
        for row, expected in zip(ranges, self.layout):
            if (not isinstance(row, dict) or row.keys() != {"partition", "offset", "length", "sha256"}
                    or type(row["offset"]) is not int or type(row["length"]) is not int
                    or (row["partition"], row["offset"], row["length"]) != expected
                    or not _hex(row["sha256"])):
                raise UIError("LINUX_RAM_RANGE")
            self.remaining.append(dict(row))
        if bridge.begin_write(permit) is not True:
            raise UIError("LINUX_RAM_DENIED")
        self.id = permit_id

    def handle(self, bridge, req, pinned, src, out):
        if not pinned or pinned["read_only"] is not False or self.ended or self.verify is not None:
            raise UIError("LINUX_RAM_DENIED")
        op, pid = req.get("op"), req.get("permit_id")
        base = {"op", "seq", "permit_id"}
        if op == "begin_write" and req.keys() == base | {"permit"}:
            self._begin(bridge, req["permit"], pinned, pid)
        elif self.id is None or pid != self.id:
            raise UIError("LINUX_RAM_PERMIT")
        elif op == "write" and req.keys() == base | {"offset", "length", "sha256"}:
            if (not self.remaining or type(req["offset"]) is not int or type(req["length"]) is not int
                    or req["length"] != self.block or not _hex(req["sha256"])
                    or self.count + self.block > self.remaining[0]["length"]
                    or req["offset"] != self.remaining[0]["offset"] + self.count):
                raise UIError("LINUX_RAM_RANGE")
            data = src.read(self.block)
            if len(data) != self.block or hashlib.sha256(data).hexdigest() != req["sha256"]:
                raise UIError("LINUX_RAM_DIGEST")
            self.digest.update(data)
            self.count += self.block
            if self.count == self.remaining[0]["length"] and self.digest.hexdigest() != self.remaining[0]["sha256"]:
                raise UIError("LINUX_RAM_DIGEST")
            n = bridge.write_at(req["offset"], data)
            if type(n) is not int or n != self.block:
                raise UIError("LINUX_RAM_SHORT_WRITE")
        elif op == "flush" and req.keys() == base:
            if (not self.remaining or self.count != self.remaining[0]["length"]
                    or self.digest.hexdigest() != self.remaining[0]["sha256"] or bridge.flush() is not True):
                raise UIError("LINUX_RAM_FLUSH")
            previous = self.remaining.pop(0)
            if self.remaining:
                self.verify = previous
            self.count, self.digest = 0, hashlib.sha256()
        elif op == "end_write" and req.keys() == base:
            if self.remaining or bridge.end_write() is not True:
                raise UIError("LINUX_RAM_END")
            self.ended = True
        else:
            raise UIError("LINUX_RAM_REQUEST")
        _send_frame(out, {**{k: v for k, v in req.items() if k != "permit"}, "ok": True})


def _exchange(bridge, src, out, ram=False):
    seq = 0
    pinned = None
    window = _WriteWindow() if ram else None
    fields = _ATTEST_FIELDS | {"ram_root"} if ram else _ATTEST_FIELDS
    while True:
        line = src.readline(4097)
        if not line:
            return
        if len(line) > 4096 or not line.endswith(b"\n"):
            raise UIError("LINUX_RO_FRAME")
        req = json.loads(line)
        seq += 1
        if not isinstance(req, dict) or type(req.get("seq")) is not int or req["seq"] != seq:
            raise UIError("LINUX_RO_SEQUENCE")
        if req.get("op") == "attest" and req.keys() == {"op", "seq", "challenge"}:
            challenge = req["challenge"]
            if not isinstance(challenge, str) or not re.fullmatch("[0-9a-f]{32}", challenge):
                raise UIError("LINUX_RO_CHALLENGE")
            proof = dict(bridge.attest(challenge))
            if proof.keys() != fields or proof["challenge"] != challenge:
                raise UIError("LINUX_RO_ATTEST")
            if ram:
                _ram_proof(proof)
            # The child validates every field, pins the identity and checks each raw MBR.
            identity = {k: v for k, v in proof.items() if k != "challenge"}
            if pinned is not None and pinned != identity:
                raise UIError("LINUX_RO_CHANGED")
            pinned = identity
            _send_frame(out, {"seq": seq, "attestation": proof})
        elif req.get("op") == "read" and req.keys() == {"op", "seq", "offset", "length"}:
            offset, length = req["offset"], req["length"]
            if (pinned is None or type(offset) is not int or type(length) is not int or
                    offset < 0 or offset % 512 or length % 512 or not 512 <= length <= 1048576
                    or offset + length > 122142720 * 512):
                raise UIError("LINUX_RO_RANGE")
            block = bridge.read_at(offset, length)
            if not isinstance(block, bytes) or len(block) != length:
                raise UIError("LINUX_RO_SHORT_READ")
            if window is not None:
                window.readback(offset, block)
            _send_frame(out, {"seq": seq, "offset": offset, "length": length,
                              "sha256": hashlib.sha256(block).hexdigest()}, block)
        elif window is not None:
            window.handle(bridge, req, pinned, src, out)
        else:
            raise UIError("LINUX_RO_REQUEST")


class _DataPipes:
    def __init__(self, bridge: LinuxRO, ram=False):
        self.bridge = bridge
        self.ram = ram
        self.error = None
        self._lock = threading.Lock()
        self._closed = False

    def _release(self):
        with self._lock:
            if not self._closed:
                self._closed = True
                try:
                    self.bridge.close()
                except Exception:
                    self.error = self.error or "LINUX_RO_CLOSE"

    def _serve(self, req, resp):
        try:
            with os.fdopen(req, "rb") as src, os.fdopen(resp, "wb", buffering=0) as out:
                _exchange(self.bridge, src, out, self.ram)
        except BaseException as exc:
            # Never include transport exception text (credentials, TLS data, payload).
            self.error = (str(exc) if type(exc) is UIError and
                          re.fullmatch(r"LINUX_(RO|RAM)_[A-Z_]{1,24}", str(exc)) else "LINUX_RO_TRANSPORT")
        finally:
            self._release()

    def spawn(self, args, **kwargs):
        import msvcrt
        owned = set()
        try:
            req, child_write = os.pipe()
            owned.update((req, child_write))
            child_read, resp = os.pipe()
            owned.update((child_read, resp))
            handles = [msvcrt.get_osfhandle(fd) for fd in (child_read, child_write)]
            info = subprocess.STARTUPINFO()
            info.lpAttributeList = {"handle_list": handles}
            kwargs["env"][_RAM_ENV if self.ram else _PIPE_ENV] = ",".join(map(str, handles))
            self._thread = threading.Thread(target=self._serve, args=(req, resp), daemon=True)
            self._thread.start()
            owned.difference_update((req, resp))
            for h in handles:
                os.set_handle_inheritable(h, True)
            return subprocess.Popen(args, startupinfo=info, **kwargs)
        finally:
            for fd in owned:
                os.close(fd)

    def close(self):
        self._release()
        if hasattr(self, "_thread"):
            self._thread.join(timeout=3)


class LynxUI:
    def __init__(self, exe: Path | str | None = None, *, authorized: bool = False,
                 linux_ro: LinuxRO | None = None, linux_ram: LinuxRAM | None = None):
        self._ram = linux_ram is not None
        if self._ram and (authorized is not True or linux_ro is not None):
            raise UIError("LINUX_RAM_AUTH_REQUIRED")
        if linux_ro is not None and not authorized:
            raise UIError("LINUX_RO_AUTH_REQUIRED")
        default = Path(__file__).with_name(EXE)
        if self._ram or not default.is_file():
            default = default.with_name(RAM_EXE)
            if not default.is_file():
                default = default.with_name(R5_EXE)
        if default.with_name(R6_EXE).is_file():
            default = default.with_name(R6_EXE)
        path = Path(exe or default).resolve(strict=True)
        # Optimized builds may inline comparisons with the CLI argument.
        binary = path.read_bytes()
        if path.name.lower() not in (EXE, RAM_EXE, R5_EXE, R6_EXE) or not all(
            key in binary for key in (b"ui_test_next", b"ui_test_report", b"lynx-ui-r3-")
        ):
            raise UIError("EXPECTED_R3_BINARY")
        if linux_ro is not None and _PIPE_ENV.encode() not in binary:
            raise UIError("LINUX_RO_BINARY_REQUIRED")
        if self._ram and (path.name.lower() not in (RAM_EXE, R5_EXE, R6_EXE) or _RAM_ENV.encode() not in binary
                          or b"LINUX_RAM_ACK" not in binary):
            raise UIError("LINUX_RAM_BINARY_REQUIRED")
        bridge = linux_ram if self._ram else linux_ro
        self._pipes = _DataPipes(bridge, self._ram) if bridge is not None else None
        self.cleanup_warning = None
        mode = "authorized-ram" if self._ram else ("authorized-a1" if authorized else "empty")
        self._id = 0
        self._answers = queue.Queue(maxsize=2)
        self._temp = tempfile.TemporaryDirectory(prefix="lynx-ui-parent-")
        try:
            env = dict(os.environ, TEMP=self._temp.name, TMP=self._temp.name)
            env.pop(_PIPE_ENV, None)
            env.pop(_RAM_ENV, None)
            spawn = self._pipes.spawn if self._pipes else subprocess.Popen
            self._child = spawn(
                [str(path), "--lynx-ui-test=" + mode], cwd=path.parent,
                stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                env=env,
                close_fds=True, creationflags=subprocess.CREATE_NO_WINDOW,
            )
        except BaseException:
            if self._pipes:
                self._pipes.close()
            dispose_profile(self._temp)
            raise
        threading.Thread(target=self._read, daemon=True).start()

    @property
    def linux_ro_error(self):
        return self._pipes.error if self._pipes else None

    @property
    def transport_error(self):
        return self.linux_ro_error

    def _read(self):
        for line in self._child.stdout:
            self._answers.put(line)
        self._answers.put(None)

    def _request(self, cmd: str, *, session_id=None):
        self._id += 1
        message = {"id": self._id, "cmd": cmd}
        if session_id is not None:
            message["session_id"] = session_id
        try:
            self._child.stdin.write(json.dumps(message).encode() + b"\n")
            self._child.stdin.flush()
            line = self._answers.get(timeout=45)
            if not line:
                raise UIError("UI_PIPE_CLOSED")
            answer = json.loads(line)
        except (OSError, ValueError, queue.Empty):
            raise UIError("UI_PIPE_ERROR") from None
        if not answer.get("ok"):
            raise UIError(answer.get("error", "UI_NOT_READY"), answer.get("ui"))
        if answer.get("id") != self._id:
            raise UIError("UI_BAD_RESPONSE")
        return answer

    def ready(self):
        return self._request("ready")["ui"]

    def state(self):
        return self._request("state")["ui"]

    def open_mcp(self):
        return self._request("open_mcp")["ui"]

    def start_mcp(self):
        return self._request("start_mcp")["ui"]

    def stop_mcp(self):
        return self._request("stop_mcp")["ui"]

    def request_preauthorization(self, session_id: str):
        """Ask R6 to review the current pairing. Only the local operator can grant consent."""
        if not self._ram or not _hex(session_id, 32):
            raise UIError("A1_PAIRING_REQUIRED")
        return self._request("request_preauthorization", session_id=session_id)["ticket"]

    def connect(self):
        """Take credentials straight from the private pipe into the HTTP client."""
        info = self._request("credentials")["credentials"]
        return LocalMCP(info["endpoint"], info["token"], ram=self._ram)

    def close(self):
        try:
            if self._child.poll() is None:
                self._request("exit")
        finally:
            try:
                self._child.stdin.close()
            except OSError:
                pass
            try:
                rc = self._child.wait(timeout=25)
            except subprocess.TimeoutExpired:
                raise UIError("UI_EXIT_TIMEOUT") from None
            finally:
                if self._pipes:
                    self._pipes.close()
            self._child.stdout.close()
            try:
                dispose_profile(self._temp)
            except UIError as exc:
                # Edge/BITS can hold a temporary download even after normal child exit.
                # Preserve the real job outcome. Never terminate a system service to
                # force deletion or mistake a locked cache for a failed backup.
                if str(exc) != "UI_PROFILE_CLEANUP_FAILED":
                    raise
                self.cleanup_warning = str(exc)
            if rc != 0:
                raise UIError("UI_EXIT_FAILED")

    def __enter__(self):
        return self

    def __exit__(self, kind, error, tb):
        try:
            self.close()
        except UIError:
            if error is None:
                raise


class LocalMCP:
    """Streamable HTTP. No redirects, proxies or logging. The token stays in memory."""
    client_name = "lynx-r3-local"

    def __init__(self, endpoint: str, token: str, *, ram=False):
        self._tools = RAM_TOOLS if ram else TOOLS
        url = urlsplit(endpoint)
        if (url.scheme != "http" or url.hostname != "127.0.0.1" or not url.port
                or url.path != "/mcp" or url.netloc != f"127.0.0.1:{url.port}"
                or url.query or url.fragment):
            raise UIError("MCP_NOT_LOCAL")
        self.endpoint = endpoint
        self._port = url.port
        self._token = token
        self._session = None
        self._id = 0
        self._version = "2025-06-18"
        result = self._rpc("initialize", {
            "protocolVersion": self._version, "capabilities": {},
            "clientInfo": {"name": self.client_name, "version": "1.0"},
        })
        self._version = result["protocolVersion"]
        self._rpc("notifications/initialized", {}, notification=True)

    def _rpc(self, method, params, notification=False):
        self._id += 1
        message = {"jsonrpc": "2.0", "method": method, "params": params}
        if not notification:
            message["id"] = self._id
        headers = {"Accept": "application/json, text/event-stream",
                   "Content-Type": "application/json", "Authorization": "Bearer " + self._token}
        if self._session:
            headers["Mcp-Session-Id"] = self._session
            headers["MCP-Protocol-Version"] = self._version
        conn = http.client.HTTPConnection("127.0.0.1", self._port, timeout=90)
        conn.set_debuglevel(0)
        try:
            conn.request("POST", "/mcp", json.dumps(message).encode(), headers)
            res = conn.getresponse()
            if res.status not in (200, 202):
                raise UIError(f"MCP_HTTP_{res.status}")
            self._session = res.getheader("Mcp-Session-Id") or self._session
            if notification:
                return
            if res.getheader("Content-Type", "").startswith("text/event-stream"):
                while True:
                    line = res.readline(8 * 1024 * 1024)
                    if not line:
                        raise UIError("MCP_NO_RESULT")
                    if not line.startswith(b"data:") or not line[5:].strip():
                        continue
                    msg = json.loads(line[5:])
                    if msg.get("id") == self._id:
                        break
            else:
                msg = json.loads(res.read(8 * 1024 * 1024))
            if msg.get("id") != self._id or "result" not in msg:
                raise UIError("MCP_RPC_FAILED")
            return msg["result"]
        except (OSError, ValueError, http.client.HTTPException):
            raise UIError("MCP_TRANSPORT_ERROR") from None
        finally:
            conn.close()

    def tools(self):
        return {t["name"] for t in self._rpc("tools/list", {})["tools"]}

    def call(self, tool, **args):
        if tool not in self._tools:
            raise UIError("TOOL_NOT_ALLOWED")
        return self._rpc("tools/call", {"name": tool, "arguments": args})

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self._token = ""
        self._session = None


def smoke(exe=None, authorized=False):
    """Never calls a hardware tool. Output is a whitelist of non-secret UI fields."""
    with LynxUI(exe, authorized=authorized) as ui:
        if not ui.ready()["ready"] or ui.open_mcp()["page"] != "mcp":
            raise UIError("NAVIGATION_FAILED")
        active = ui.start_mcp()
        if not active["endpoint"] or active["lan"]:
            raise UIError("LISTENER_FAILED")
        with ui.connect() as mcp:
            tools = mcp.tools()
            if tools != TOOLS or mcp.call("lynx_ports").get("isError"):
                raise UIError("TOOL_CHECK_FAILED")
        if ui.stop_mcp()["endpoint"] or ui.state()["endpoint"]:
            raise UIError("STOP_FAILED")
    return {"ready": True, "page": active["page"], "endpoint_during_test": active["endpoint"],
            "ports": active["ports"], "busy": active["busy"], "authenticated": True,
            "tools": sorted(tools), "stopped": True, "exited": True}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", type=Path)
    parser.add_argument("--authorized-a1", action="store_true", help="Read current fixed A1 bindings")
    options = parser.parse_args()
    try:
        print(json.dumps(smoke(options.exe, options.authorized_a1), ensure_ascii=False))
    except UIError as exc:
        print(json.dumps({"ok": False, "error": str(exc)}))
        raise SystemExit(1)
