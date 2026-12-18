"""One private stdin request per GUI action. Never load code from task paths."""
import json
import math
from pathlib import Path
import re
import sys
import time

from lynx_ab1 import AB1, AB1Error


def emit(**event):
    print(json.dumps(event, allow_nan=False, separators=(",", ":")), flush=True)


def require(test, code):
    if not test:
        raise AB1Error(code)


def read_json(path, code):
    try:
        with path.open("rb") as f:
            raw = f.read(32769)
        require(len(raw) <= 32768, code)
        data = json.loads(raw.decode("utf-8-sig"))
        require(type(data) is dict, code)
        return data
    except (OSError, ValueError, RecursionError):
        raise AB1Error(code) from None


def check_grant(path, expected):
    code = "AB1_GRANT_MISMATCH"
    require(path and path.suffix.lower() != ".spent" and not path.with_suffix(".spent").exists(),
            "AB1_GRANT_SPENT")
    permit = read_json(path, "AB1_GRANT_REQUIRED")
    for key in ("cid_sha256", "mbr_sha256", "data_uuid_sha256", "serial",
                "boot_id", "sha256", "current", "target"):
        require(expected.get(key) and permit.get(key) == expected[key], code)
    for key in ("version", "payload", "size", "baud", "confirmed"):
        if key in permit and key in expected:
            require(permit[key] == expected[key], code)
    expires = permit.get("expires")
    require(type(expires) in (int, float) and math.isfinite(expires) and
            time.time() < expires, "AB1_GRANT_EXPIRED")


def execute(req, board_type, verifier, notify=emit):
    action = req["action"]
    require(action in ("status", "preview", "apply"), "AB1_ACTION")
    pair = read_json(Path(req["pair"]), "AB1_PAIR_REQUIRED")
    port = pair.get("serial", "")
    require(re.fullmatch(r"COM[1-9][0-9]{0,3}", port) and int(port[3:]) <= 4096 and
            pair.get("sector_size") == 512 and
            pair.get("sectors") == 122142720 and pair.get("adapter") and
            all(re.fullmatch("[0-9a-f]{64}", pair.get(k, "")) for k in
                ("cid_sha256", "mbr_sha256", "data_uuid_sha256", "tls_sha256")),
            "AB1_PAIR_MISMATCH")
    grant = Path(req["grant"]) if action == "apply" else None
    path = req.get("package")
    if action != "status":
        notify(stage="signature")
        capsule = AB1(None, verifier).inspect(path)
        if grant:
            # Reject a different board or image even before opening the port.
            early = read_json(grant, "AB1_GRANT_REQUIRED")
            require(all(early.get(k) == pair[k] for k in
                        ("cid_sha256", "mbr_sha256", "data_uuid_sha256", "serial"))
                    and early.get("sha256") == capsule["sha256"], "AB1_GRANT_MISMATCH")
    notify(stage="pairing")
    try:
        board = board_type(pair, grant)
    except Exception:
        raise AB1Error("AB1_CONNECTION") from None
    try:
        client = AB1(board, verifier)
        status = client.status()
        require(status["serial"] == port and all(status.get(k) == pair.get(k) for k in
                ("cid_sha256", "mbr_sha256", "data_uuid_sha256")), "AB1_PAIR_MISMATCH")
        notify(stage="paired", status=status)
        if action == "status":
            return dict(state="status", status=status)
        require(not status["blocked_by"], status["blocked_by"])
        expected = {k: status[k] for k in
                    ("cid_sha256", "mbr_sha256", "data_uuid_sha256", "serial",
                     "boot_id", "baud", "current", "confirmed")}
        expected.update(target=status["standby"])
        expected.update({k: capsule[k] for k in ("sha256", "version", "payload", "size")})
        if grant:
            check_grant(grant, expected)
            require(req.get("auto") is True or req.get("preview") == expected,
                    "AB1_PREVIEW_CHANGED")
        notify(stage="verifying")
        plan = client.plan(path)
        require(plan["expected"] == expected, "AB1_STATE_CHANGED")
        report = dict(status=plan["status"], expected=expected, target=plan["target"],
                      root=plan["root"], bank_start_mib=plan["bank_start_mib"],
                      preserve=plan["preserve"], board_verified=True, trial_once=True)
        if not grant:
            return dict(state="preview", **report)
        check_grant(grant, expected)
        notify(stage="submitting", **report)
        try:
            result = client.apply(path, plan)
        except AB1Error as exc:
            if exc.code != "AB1_APPLY_UNKNOWN":
                raise
            return dict(state="unknown", error=exc.code, job=getattr(board, "job", None),
                        **report)
        return dict(**report, state=result["state"], accepted=result["accepted"],
                    job=getattr(board, "job", None))
    finally:
        board.s.close()


def main():
    try:
        from a1_bridge import Board
        req = json.load(sys.stdin.buffer)
        result = execute(req, Board, Path(sys.executable).with_name("lynx-ab1.exe"))
    except AB1Error as exc:
        result = dict(state="failed", error=exc.code)
    except Exception:
        result = dict(state="unknown", error="AB1_WORKER")
    emit(**result)


if __name__ == "__main__":
    main()
