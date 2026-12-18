"""LYNX Imager AB1 v1. Trusted caller supplies one paired, authorized RK bridge.

This is deliberately independent of legacy Linux RAM / RockUSB writers. The bridge
owns authentication and the board-side handoff. No command or plugin loader.
"""
from __future__ import annotations

import json
import os
from pathlib import Path
import re
import secrets
import subprocess
import threading
import time
from typing import Protocol


class Bridge(Protocol):
    def status(self) -> dict: ...
    def verify(self, path: str, expected: dict) -> dict: ...
    def apply(self, expected: dict) -> dict: ...


class AB1Error(RuntimeError):
    """Only stable error codes cross the bridge. Never echo transport exceptions."""

    def __init__(self, code: str):
        self.code = code
        super().__init__(code)


def _encode(obj) -> bytes:
    try:
        return json.dumps(obj, sort_keys=True, allow_nan=False,
                          separators=(",", ":")).encode("ascii")
    except (TypeError, ValueError, RecursionError):
        raise AB1Error("AB1_JSON") from None


def _local(path) -> str:
    name = os.fspath(path)
    if not isinstance(name, str) or "\0" in name:
        raise AB1Error("AB1_LOCAL_FILE")
    if os.name == "nt":
        # Tauri's resource_dir may be a verbatim local drive path. Only strip
        # this exact form, never an UNC, device, volume or GLOBALROOT prefix.
        if re.match(r"^\\\\\?\\[A-Za-z]:\\", name):
            name = name[4:]
            if any(p in ("", ".", "..") or p.endswith((" ", "."))
                   for p in name[3:].split("\\")):
                raise AB1Error("AB1_LOCAL_FILE")
        elif name.replace("/", "\\").startswith("\\\\"):
            raise AB1Error("AB1_LOCAL_FILE")
    name = os.path.abspath(name)
    if os.name == "nt":
        drive, rest = os.path.splitdrive(name)
        if (not re.fullmatch(r"[A-Za-z]:", drive) or ":" in rest or
                any(Path(part).is_reserved() for part in Path(name).parts[1:])):
            raise AB1Error("AB1_LOCAL_FILE")
    return name


class AB1:
    """One instance per paired connection. An apply attempt ends submission."""

    def __init__(self, bridge: Bridge, executable=None):
        self._bridge = bridge
        self._exe = _local(executable or Path(__file__).with_name("lynx-ab1.exe"))
        self._lock = threading.Lock()
        self._pending = None
        self._submitted = False

    def _cli(self, operation, path=None, observation=None):
        args = [self._exe, operation]
        if path is not None:
            args.append(_local(path))
        raw = _encode(observation) if observation is not None else b""
        if len(raw) > 16384:
            raise AB1Error("AB1_INPUT_SIZE")
        try:
            proc = subprocess.run(
                args, input=raw, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                timeout=120, check=False, creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0)
            )
            value = json.loads(proc.stdout)
        except (subprocess.SubprocessError, OSError, ValueError):
            raise AB1Error("AB1_VERIFIER_UNAVAILABLE") from None
        if not isinstance(value, dict):
            raise AB1Error("AB1_BAD_RESPONSE")
        if proc.returncode != 0 or "error" in value:
            raise AB1Error(value.get("error", "AB1_VERIFIER_FAILED"))
        return value

    def _read(self):
        try:
            state = self._bridge.status()
        except Exception:
            raise AB1Error("AB1_STATUS_UNAVAILABLE") from None
        if type(state) is not dict:
            raise AB1Error("AB1_STATUS_SCHEMA")
        return state

    def status(self) -> dict:
        with self._lock:
            return self._cli("status", observation=self._read())

    def inspect(self, path) -> dict:
        """Local verification only. No calls to the bridge."""
        return self._cli("inspect", path)

    def plan(self, path) -> dict:
        """Stage and verify one candidate. A new plan invalidates any earlier plan."""
        with self._lock:
            if self._submitted:
                raise AB1Error("AB1_STATUS_ONLY")
            self._pending = None
            path = _local(path)
            report = self._cli("plan", path, self._read())
            expected = report["expected"]
            try:
                actual = self._bridge.verify(path, expected.copy())
            except Exception:
                raise AB1Error("AB1_BOARD_VERIFY_FAILED") from None
            if type(actual) is not dict or any(
                actual.get(k) != expected[k] for k in ("sha256", "payload", "version")
            ):
                raise AB1Error("AB1_BOARD_VERIFY_MISMATCH")
            if self._cli("status", observation=self._read()) != report["status"]:
                raise AB1Error("AB1_STATE_CHANGED")
            report.update(board_verified=True, plan_id=secrets.token_hex(16))
            # Retain an immutable copy. Never trust a caller-supplied target or digest.
            self._pending = (path, _encode(report), time.monotonic() + 900)
            return report

    def apply(self, path, plan: dict) -> dict:
        """One explicit submission. The trusted bridge rechecks actual authorization,
        identity and staged hash under lock immediately before a1-upgrade apply.
        """
        with self._lock:
            if self._submitted:
                raise AB1Error("AB1_STATUS_ONLY")
            pending, self._pending = self._pending, None
            if pending is None:
                raise AB1Error("AB1_NO_PLAN")
            origin, snapshot, expires = pending
            if _local(path) != origin or _encode(plan) != snapshot:
                raise AB1Error("AB1_PLAN_MISMATCH")
            if time.monotonic() >= expires:
                raise AB1Error("AB1_EXPIRED")
            trusted = json.loads(snapshot)
            current = self._cli("plan", origin, self._read())
            current.update(board_verified=True, plan_id=trusted["plan_id"])
            if _encode(current) != snapshot:
                raise AB1Error("AB1_STATE_CHANGED")
            if time.monotonic() >= expires:
                raise AB1Error("AB1_EXPIRED")
            self._submitted = True  # Includes disconnects or malformed acknowledgements.
            try:
                reply = self._bridge.apply(trusted["expected"].copy())
            except Exception:
                raise AB1Error("AB1_APPLY_UNKNOWN") from None
            if type(reply) is not dict or reply.get("accepted") is not True:
                raise AB1Error("AB1_APPLY_UNKNOWN")
            return {"accepted": True, "state": "submitted", "target": trusted["target"],
                    "payload": trusted["expected"]["payload"], "plan_id": trusted["plan_id"]}

    def outcome(self, plan: dict) -> dict:
        """Read-only comparison after reconnection. Does not prove installed version."""
        status = self.status()
        expected = plan["expected"]
        keys = ("cid_sha256", "mbr_sha256", "serial", "baud", "data_uuid_sha256")
        if any(status.get(k) != expected.get(k) for k in keys):
            raise AB1Error("AB1_DEVICE_CHANGED")
        target = expected["target"]
        if status["pending"] is not None:
            phase = "pending_trial" if status["pending"] == target else "unexpected_trial"
        elif status["boot_id"] == expected["boot_id"]:
            phase = "awaiting_reboot_or_unknown"
        elif status["current"] != target:
            phase = "original_slot_or_fallback"
        elif status["confirmed"] != target:
            phase = "trial_failed" if status["health"] == "failed" else "trial_running"
        elif status["health"] == "healthy" and status["data_ready"]:
            phase = "slot_confirmed"
        else:
            phase = "awaiting_health"
        return {"phase": phase, "status": status, "target": target}
