"""A1 Linux RO example. The trusted RK parent supplies a live paired bridge.
No standalone connection, USB probing, credential storage or implicit board selection.
"""
from __future__ import annotations

import json
from pathlib import Path
import re
import time

from lynx_ui_test import LinuxRO, LynxUI, PAIRING_SERIAL, UIError, TOOLS


def call(mcp, tool, **args):
    reply = mcp.call(tool, **args)
    if reply.get("isError"):
        raise UIError("MCP_TOOL_FAILED_" + tool, reply)
    return json.loads(reply["content"][0]["text"])


def wait(mcp, ticket, progress=None):
    """Only the individual RPCs have a deadline. No global timeout on active jobs."""
    while True:
        state = call(mcp, "lynx_job", job_id=ticket["job_id"])
        if state.get("transport") != "linux-ro" or state.get("read_only") is not True:
            raise UIError("EXPECTED_LINUX_RO")
        if progress is not None:
            progress(state)
        if state["status"] == "SUCCEEDED":
            result = state["result"]
            if result.get("transport") != "linux-ro" or result.get("read_only") is not True:
                raise UIError("EXPECTED_READ_ONLY_RESULT")
            return result
        if state["status"] != "RUNNING":
            raise UIError("A1_JOB_FAILED", state)
        time.sleep(1)


def backup(bridge: LinuxRO, *, port: str, product: str, image: Path | str,
           progress=None, exe=None, preview_only=False):
    """Return inspection, plan and (unless preview_only) verified local backup metadata."""
    with LynxUI(exe, authorized=True, linux_ro=bridge) as ui:
        ui.ready()
        rows = ui.open_mcp()["ports"]
        selected = [p for p in rows if p["port"] == port and p["product"] == product
                    and p["enabled"] and p["authorized"] and not p["busy"]]
        if len(selected) != 1:
            raise UIError("EXPECTED_ONE_AUTHORIZED_PORT")
        if ui.start_mcp()["lan"]:
            raise UIError("EXPECTED_LOCAL_MCP")
        with ui.connect() as mcp:
            if mcp.tools() != TOOLS:
                raise UIError("EXPECTED_R3_TOOLS")
            target = call(mcp, "lynx_inspect", port=port, product=product,
                          storage="emmc-user", transport="linux-ro")
            active = target["session_id"]
            try:
                if (target["transport"] != "linux-ro" or target["mode"] != "Linux"
                        or target.get("read_only") is not True or target["capacity_sectors"] != 122142720
                        or target["pairing"]["serial_port"] != PAIRING_SERIAL or not target["compatible"]
                        or target["capabilities"]["write"] or target["capabilities"]["restore"]):
                    raise UIError("EXPECTED_A1_LINUX_RO")
                task = call(mcp, "lynx_plan", session_id=active, image=str(image),
                            mode="preserve_data", partitions=["p2", "p1"])
                active = task["job_id"]
                plan = wait(mcp, task, progress)
                active = plan["plan_id"]
                report = {"inspect": target, "plan": plan}
                if not preview_only:
                    task = call(mcp, "lynx_backup", plan_id=active)
                    active = task["job_id"]
                    saved = wait(mcp, task, progress)
                    active = None
                    if (saved["p3"] != "hash_only" or
                            not re.fullmatch("[a-f0-9]{64}", saved["p3_sha256"]) or
                            saved["p3_sha256"] != saved["record"]["backup"]["hashes"]["p3"]):
                        raise UIError("EXPECTED_P3_DIGEST")
                    report["backup"] = saved
            finally:
                if active:
                    mcp.call("lynx_partition_cancel", id=active)
        ui.stop_mcp()
    if ui.cleanup_warning:
        report["cleanup_warning"] = ui.cleanup_warning
    return report
