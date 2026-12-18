"""LYNX R5. Running this file only checks local inventory, without a board.

Import preview or update from a trusted R4 parent with an exclusively paired
RAM bridge. Each call consumes its own bridge. Never retry a failed request.
"""
import json
from a1_ram import (
    authorization_status, connect, local_authorization_status,
    plan_and_backup, request_update,
)


def preview(bridge, port, product, image, progress=None):
    """Inspect and preview a signed image. Do not request backup or write."""
    with connect(bridge, port=port, product=product) as (mcp, target):
        status = authorization_status(target)
        plan, _ = plan_and_backup(mcp, target, image, preview_only=True, progress=progress)
        return status, plan


def update(bridge, port, product, image, progress=None):
    """Explicitly request a real p2 → p1 update. May proceed without a prompt."""
    with connect(bridge, port=port, product=product) as (mcp, target):
        if target["read_only"] or not target["compatible"]:
            raise RuntimeError("A1 is not eligible for update")
        status = authorization_status(target)
        plan, saved = plan_and_backup(mcp, target, image, progress=progress)
        # This can write immediately when an exact local grant already exists.
        result, verified = request_update(mcp, plan, saved, progress=progress)
        decision = result["authorization"]
        if (decision != verified["authorization"]
                or decision["backup_id"] != saved["backup_id"]
                or decision["plan_sha256"] != plan["plan_sha256"]
                or decision["source_sha256"] != plan["source_sha256"]):
            raise RuntimeError("Check the existing job report. Do not retry.")
        return status, result, verified


if __name__ == "__main__":
    print(json.dumps(local_authorization_status()))
