"""R6 examples for the trusted R4/R5 RAM parent. Run directly for inventory only.
Each call consumes its own paired bridge. Never retry a failed write automatically.
"""
import json
from a1_ram import connect, local_authorization_status, plan_and_backup, preauthorize_only, request_update


def enroll(bridge, port, product, progress=None):
    """Pair, request local enrollment if needed, release. No device write or backup."""
    return preauthorize_only(bridge, port=port, product=product, progress=progress)


def update(bridge, port, product, image, progress=None):
    """Explicit request for a real upgrade. A matching grant can write without another prompt."""
    with connect(bridge, port=port, product=product, preauthorize=True, progress=progress) as (mcp, target):
        if target["read_only"] or not target["capabilities"]["write"]:
            raise RuntimeError("Read-only session. Re-pair in RAM maintenance mode for an update.")
        grant = target["preauthorization"]
        plan, saved = plan_and_backup(mcp, target, image, progress=progress)
        result, verified = request_update(mcp, plan, saved, progress=progress)
        decision = result["authorization"]
        if (decision != verified["authorization"] or decision["mode"] != "remembered"
                or decision["grant_id"] != grant["grant_id"]
                or decision["scope_sha256"] != grant["scope_sha256"]
                or decision["backup_id"] != saved["backup_id"]
                or decision["plan_sha256"] != plan["plan_sha256"]
                or decision["source_sha256"] != plan["source_sha256"]):
            raise RuntimeError("Inspect the existing job report. Do not retry.")
        return grant, result, verified


if __name__ == "__main__":
    print(json.dumps(local_authorization_status()))
