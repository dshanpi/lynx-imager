"""R4–R6 paired A1 helpers. Explicit requests only. Never approve, reboot or retry a write."""
from contextlib import contextmanager
import json
from pathlib import Path
import re
import subprocess
import time

from a1_linux_backup import call
from lynx_ui_test import LynxUI, PAIRING_SERIAL, RAM_TOOLS, UIError, R5_EXE, R6_EXE


@contextmanager
def connect(bridge, *, port, product, exe=None, preauthorize=False, progress=None):
    """Stay in this context until the job reaches a terminal state."""
    with LynxUI(exe, authorized=True, linux_ram=bridge) as ui:
        ui.ready()
        rows = ui.open_mcp()["ports"]
        selected = [p for p in rows if p["port"] == port and p["product"] == product
                    and p["enabled"] and p["authorized"] and not p["busy"]]
        if len(selected) != 1 or ui.start_mcp()["lan"]:
            raise UIError("EXPECTED_LOCAL_AUTHORIZED_A1")
        with ui.connect() as mcp:
            if mcp.tools() != RAM_TOOLS:
                raise UIError("EXPECTED_R4_TOOLS")
            target = call(mcp, "lynx_inspect", port=port, product=product,
                          storage="emmc-user", transport="linux-ram")
            proof = target["pairing"]
            if (target["transport"] != "linux-ram" or target["mode"] != "Linux"
                    or target["capacity_sectors"] != 122142720 or target["logical_sector_bytes"] != 512
                    or proof["serial_port"] != PAIRING_SERIAL or proof["ram_root"] is not True
                    or target["read_only"] is not proof["read_only"] or proof["usb_probed"] is not False):
                raise UIError("EXPECTED_A1_RAM")
            mcp._a1_idle_id = target["session_id"]
            try:
                if preauthorize:
                    _early_review(ui, mcp, target, progress)
                yield mcp, target
            finally:
                # Only release our parked session/plan. Job IDs have the a1- prefix.
                if re.fullmatch("[a-f0-9]{32}", mcp._a1_idle_id):
                    mcp.call("lynx_partition_cancel", id=mcp._a1_idle_id)
        ui.stop_mcp()


def _early_review(ui, mcp, target, progress):
    status = target.get("preauthorization")
    if (target.get("compatible") is not True or not isinstance(status, dict)
            or (status.get("can_remember") is not True and status.get("matched") is not True)):
        raise UIError("A1_PREAUTHORIZATION_UNAVAILABLE")
    sid = target["session_id"]
    ticket = ui.request_preauthorization(sid)
    result = wait(mcp, ticket, progress)
    audit = result.get("authorization")
    if (result.get("session_id") != sid or result.get("read_only") is not target["read_only"]
            or result.get("touched") != [] or result.get("wrote_device") is not False
            or not isinstance(audit, dict) or audit.get("matched") is not True
            or audit.get("scope", {}).get("serial_port") != PAIRING_SERIAL
            or not re.fullmatch("[a-f0-9]{32}", audit.get("grant_id") or "")
            or not re.fullmatch("[a-f0-9]{64}", audit.get("scope_sha256") or "")
            or audit["scope_sha256"] != status.get("scope_sha256")
            or audit.get("key_spki_sha256") != status.get("key_spki_sha256")
            or audit.get("restore_requires_local_confirmation") is not True
            or (status.get("matched") is True and (
                audit.get("mode") != "remembered" or audit["grant_id"] != status.get("grant_id")))
            or (status.get("matched") is not True and (
                audit.get("mode") != "local_preauthorization" or audit.get("saved") is not True
                or audit.get("original_job") != ticket["job_id"]))):
        raise UIError("A1_PREAUTHORIZATION_MISMATCH")
    target["preauthorization"] = audit
    if not target["read_only"]:
        target["authorization"] = dict(audit)
        target["capabilities"]["local_confirmation"] = False
        target["capabilities"]["write_requires"] = "signed_a1_image_verified_backup_and_matching_local_grant"


def preauthorize_only(bridge, *, port, product, exe=None, progress=None):
    """Inspect and request local enrollment only. No image, backup or device write."""
    with connect(bridge, port=port, product=product, exe=exe,
                 preauthorize=True, progress=progress) as (_, target):
        return target["preauthorization"]


def local_authorization_status(exe=None):
    """Offline inventory only. A stored grant does not imply that a board matches."""
    default = Path(__file__).with_name(R6_EXE)
    path = Path(exe or (default if default.is_file() else default.with_name(R5_EXE))).resolve(strict=True)
    if path.name.lower() not in (R5_EXE, R6_EXE):
        raise UIError("EXPECTED_R5_OR_R6_BINARY")
    p = subprocess.run([str(path), "--a1-authorization-status"], input=b"", stdout=subprocess.PIPE,
                       stderr=subprocess.DEVNULL, timeout=15)
    if p.returncode:
        raise UIError("R5_STATUS_UNAVAILABLE")
    status = json.loads(p.stdout)
    if not isinstance(status, dict) or type(status.get("stored")) is not bool:
        raise UIError("INVALID_R5_STATUS")
    return status


def authorization_status(target):
    """Read the inspection snapshot. Never create a grant or request an update."""
    status = target.get("authorization")
    if not isinstance(status, dict) or target.get("transport") != "linux-ram":
        raise UIError("R5_AUTHORIZATION_UNAVAILABLE")
    return dict(status)


def wait(mcp, ticket, progress=None):
    """No deadline on running jobs. Approval is only accepted in the native LYNX window."""
    job_id = ticket["job_id"]
    while True:
        state = call(mcp, "lynx_job", job_id=job_id)
        if state["job_id"] != job_id or state.get("transport") != "linux-ram":
            raise UIError("UNEXPECTED_JOB")
        if progress:
            progress(state)
        if state["status"] == "SUCCEEDED":
            result = state["result"]
            if result.get("transport") != "linux-ram" or state.get("persistence_error"):
                raise UIError("CHECK_JOB_REPORT", state)
            return result
        if state["status"] not in ("RUNNING", "AWAITING_CONFIRMATION", "CANCELLING"):
            if state.get("error_code") in ("APPROVAL_DECLINED", "APPROVAL_TIMEOUT"):
                raise UIError("A1_" + state["error_code"], state)
            raise UIError("A1_" + state["status"], state)
        time.sleep(1)


def plan_and_backup(mcp, target, image, *, preview_only=False, progress=None):
    if not target["compatible"]:
        raise UIError("ONLY_RECOVERY_ALLOWED")
    ticket = call(mcp, "lynx_plan", session_id=target["session_id"], image=str(image),
                  mode="preserve_data", partitions=["p2", "p1"])
    plan = wait(mcp, ticket, progress)
    mcp._a1_idle_id = plan["plan_id"]
    if (plan["read_only"] is not target["read_only"] or plan["identity"] != target["identity"]
            or [p["name"] for p in plan["ranges"]["write"]] != ["p2", "p1"]
            or {p["name"] for p in plan["ranges"]["protect"]} != {"boot", "gap", "p3"}):
        raise UIError("UNEXPECTED_PLAN")
    if preview_only:
        call(mcp, "lynx_partition_cancel", id=plan["plan_id"])
        mcp._a1_idle_id = ""
        return plan, None
    saved = wait(mcp, call(mcp, "lynx_backup", plan_id=plan["plan_id"]), progress)
    if (saved["p3"] != "hash_only" or saved["read_only"] is not target["read_only"]
            or not re.fullmatch("[a-f0-9]{64}", saved["p3_sha256"])
            or saved["p3_sha256"] != saved["record"]["backup"]["hashes"]["p3"]
            or saved["record"]["journal"]["status"] != "BACKED_UP"
            or saved["record"]["journal"]["touched"]):
        raise UIError("CHECK_BACKUP")
    return plan, saved


def _verified(mcp, ticket, expected_status, progress):
    result = wait(mcp, ticket, progress)
    verify = call(mcp, "lynx_verify", job_id=ticket["job_id"], scope="all")
    if (verify["verified"] is not True or result["rebooted"] is not False
            or result["record"]["journal"]["status"] != expected_status
            or result["p3_before"] != result["p3_after"]
            or {c["partition"] for c in verify["checks"]} != {"boot", "gap", "p1", "p2", "p3"}
            or not all(c["matched"] for c in verify["checks"])):
        raise UIError("CHECK_READBACK", verify)
    return result, verify


def request_update(mcp, plan, saved, *, progress=None):
    """Can immediately write on R5/R6 when a matching local grant exists."""
    if (not saved or plan["read_only"] is not False or saved["read_only"] is not False
            or saved["plan_id"] != plan["plan_id"] or saved["plan_sha256"] != plan["plan_sha256"]):
        raise UIError("EXPECTED_MATCHING_WRITABLE_PLAN")
    ticket = call(mcp, "lynx_write", plan_id=plan["plan_id"], plan_sha256=plan["plan_sha256"],
                  backup_id=saved["backup_id"])
    return _verified(mcp, ticket, "UPDATED", progress)


def request_restore(mcp, target, backup_id, *, progress=None):
    """Freshly paired instance, exact backup ID. Never called automatically."""
    if (target["read_only"] is not False or not target["capabilities"]["restore"]
            or not any(r["backup"]["id"] == backup_id
                       and r["journal"]["status"] in ("UPDATED", "NEEDS_RECOVERY")
                       for r in target["backups"])):
        raise UIError("EXPECTED_MATCHING_RECOVERY_RECORD")
    ticket = call(mcp, "lynx_restore", session_id=target["session_id"], backup_id=backup_id)
    return _verified(mcp, ticket, "RESTORED", progress)
