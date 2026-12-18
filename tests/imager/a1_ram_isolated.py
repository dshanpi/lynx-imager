"""Exercise R4/R5/R6 on an isolated release build with a disposable ID. No physical endpoints.

R4/R5 require the public signed fixture. None of the test bridges permit writes.
The optional --full run streams the entire synthetic p3 to verify the real read-only path.
R6 uses only synthetic headers. Its third run changes the p3 UUID before a request can open a window.
"""
from contextlib import nullcontext
from pathlib import Path
import json
import os
import re
import sqlite3
import sys

from a1_linux_isolated import Synthetic, P3, CAP, PRODUCT, PORT, EXPECTED
from a1_ram import authorization_status, connect, local_authorization_status, plan_and_backup
from lynx_ui_test import PAIRING_SERIAL, UIError


class Headers:
    def seek(self, offset):
        self.offset = offset

    def read(self, length):
        assert length <= 2048
        data = bytearray(length)
        if self.offset == 65536 * 512:
            data[1080:1082] = b"\x53\xef"
            data[1120] = 0x40
        if self.offset == 262144 * 512:
            data[:4] = b"hsqs"
        return bytes(data)


class NoWrite(Synthetic):
    def __init__(self, image, read_only):
        super().__init__(image)
        self.read_only = read_only
        self.write_calls = 0

    def attest(self, challenge):
        return dict(super().attest(challenge), ram_root=True, read_only=self.read_only)

    def begin_write(self, permit):
        self.write_calls += 1
        raise AssertionError("no writes")


class ChangedPairing(NoWrite):
    observed = 0

    def read_at(self, offset, length):
        data = super().read_at(offset, length)
        if offset == P3:
            self.observed += 1
            if self.observed > 1:
                return data[:1128] + b"\x02" + data[1129:]
        return data


def isolated(exe, app_id, image, full):
    generation = {"lynx-imager-ui-r5.exe":"r5", "lynx-imager-ui-r6.exe":"r6"}.get(exe.name, "r4")
    if not __debug__ or not re.fullmatch(r"com\.dshanpi\.lynx-offline-"+generation+r"-[a-f0-9]{16}", app_id):
        raise ValueError("requires disposable ID and Python assertions")
    if app_id.encode() not in exe.read_bytes() or (generation != "r6" and image.stat().st_size != P3):
        raise ValueError("only the separately compiled isolated executable and public test image")
    local = Path(os.environ["LOCALAPPDATA"])/(app_id+".a1-ram-"+("r5" if generation == "r6" else generation))
    roaming = Path(os.environ["APPDATA"])/app_id
    local.mkdir()
    roaming.mkdir()
    db_path = roaming/"imager-station.sqlite"
    location = "PCIROOT(0)#PCI(1400)#USBROOT(0)#USB(8)"
    config = dict(recipes={PRODUCT: dict(name=PRODUCT, model="RK3576", chipModel="RK3576",
                                         medium="eMMC", kind="openrockcli", image="", options=None,
                                         deviceId=None)},
                  ports={PORT: dict(enabled=True, agentFlash=True, agentBind=False, selected=PRODUCT,
                                    routes={PRODUCT:"0:"+location}, physical="location:"+location.lower())})
    db = sqlite3.connect(db_path)
    db.executescript("CREATE TABLE settings(id INTEGER PRIMARY KEY,data TEXT NOT NULL);"
                     "CREATE TABLE jobs(port TEXT,finished INTEGER);")
    db.execute("INSERT INTO settings VALUES (1,?)", (json.dumps(config),))
    db.commit()
    db.close()
    root = local/"a1-partition-backups"
    try:
        if generation in ("r5", "r6"):
            assert local_authorization_status(exe) == {"stored":False,"reason":"not_enrolled"}
            assert not list(local.iterdir())
            print("PASS offline inventory with no station or grant changes", flush=True)
        if generation == "r6" and PAIRING_SERIAL == "COM117":
            def set_fixture_serial(serial):
                config["ports"][PORT]["boards"] = {PRODUCT: [
                    dict(id="synthetic", name="test", serial=dict(
                        port=serial, vid=1, pid=1, serialNumber="test", interfaceNumber=0))]}
                db = sqlite3.connect(db_path)
                try:
                    db.execute("UPDATE settings SET data=? WHERE id=1", (json.dumps(config),))
                    db.commit()
                finally:
                    db.close()

            set_fixture_serial("COM114")
            f = NoWrite(Headers(), True)
            try:
                with connect(f, port=PORT, product=PRODUCT, exe=exe):
                    raise AssertionError("conflicting binding")
            except UIError as exc:
                assert str(exc) == "MCP_TOOL_FAILED_lynx_inspect" and "LINUX_RO_SERIAL" in str(exc.ui)
            assert not f.calls and not f.write_calls and f.closed == 1
            print("PASS COM114 saved board rejected before reads", flush=True)
            set_fixture_serial("COM117")
        with (nullcontext(Headers()) if generation == "r6" else image.open("rb")) as handle:
            bridges = []
            for ro in (False, True):
                f = NoWrite(handle, ro)
                bridges.append(f)
                with connect(f, port=PORT, product=PRODUCT, exe=exe) as (mcp, t):
                    assert t["read_only"] is ro and Path(t["backup_directory"]) == root
                    assert t["pairing"]["serial_port"] == PAIRING_SERIAL
                    assert t["key"].startswith("linux-ram:" + PAIRING_SERIAL + ":")
                    assert t["capabilities"]["write"] is not ro
                    assert t["capabilities"]["restore"] is not ro
                    assert not t["capabilities"]["erase"] and not t["capabilities"]["reboot"]
                    sid = t["session_id"]
                    if generation in ("r5", "r6"):
                        status = authorization_status(t)
                        assert status["matched"] is False and status["can_remember"] is not ro
                        assert status["reason"] == ("ineligible" if ro else "not_enrolled")
                        assert status["restore_requires_local_confirmation"] is True
                        assert mcp.call("lynx_write", plan_id=sid, plan_sha256="1"*64,
                                        backup_id="a"*32, remember=True).get("isError")
                        assert not (local/"a1-consent-v1.dpapi").exists()
                        if generation == "r6":
                            assert t["preauthorization"]["reason"] == "not_enrolled"
                            assert t["preauthorization"]["can_remember"] is True
                            assert t["preauthorization"]["restore_requires_local_confirmation"] is True
                        print("PASS authorization snapshot", status["reason"], flush=True)
                    assert mcp.call("lynx_backup", session_id=sid, partition=3).get("isError")
                    assert mcp.call("lynx_plan", session_id=sid, image=str(image), partitions=["p1"]).get("isError")
                    assert mcp.call("lynx_write", plan_id=sid, plan_sha256="1"*64, backup_id="a"*32).get("isError")
                    assert mcp.call("lynx_write", plan_id=sid, plan_sha256="1"*64,
                                    backup_id="a"*32, approved=True).get("isError")
                    if ro:
                        assert mcp.call("lynx_restore", session_id=sid, backup_id="a"*32).get("isError")
                    print("PASS inspect, ten-tool scope and refusal of invalid requests, read_only =", ro, flush=True)
                    if generation == "r6":
                        assert f.calls == 4 and f.write_calls == 0
                        continue
                    def progress(state):
                        done = state.get("done_bytes",0)
                        if state.get("total_bytes") == CAP-P3 and done:
                            print("p3", done, flush=True)
                    plan, saved = plan_and_backup(mcp, t, str(image)+(".gz" if ro else ""),
                                                 preview_only=not (ro and full), progress=progress)
                    print("PASS signed preserve_data preview, read_only =", ro, flush=True)
                    if saved:
                        assert saved["p3_sha256"] == EXPECTED and f.offset == CAP
                        assert not saved["record"]["journal"]["touched"]
                        assert mcp.call("lynx_write", plan_id=plan["plan_id"], plan_sha256=plan["plan_sha256"],
                                        backup_id=saved["backup_id"]).get("isError")
                        print("PASS full synthetic RO backup and blocked write after backup", flush=True)
            assert all(b.write_calls == 0 and b.closed == 1 for b in bridges)
            if generation == "r6":
                f = ChangedPairing(handle, True)
                try:
                    with connect(f, port=PORT, product=PRODUCT, exe=exe, preauthorize=True):
                        raise AssertionError("changed UUID must fail before local confirmation")
                except UIError as exc:
                    assert str(exc) == "A1_FAILED" and exc.ui["operation"] == "preauthorize"
                    assert "设备或分区表已改变" in exc.ui["error"]
                    if PAIRING_SERIAL == "COM117":
                        assert exc.ui["pairing"]["serial_port"] == PAIRING_SERIAL
                        job = json.loads((root/"jobs"/(exc.ui["job_id"]+".json")).read_bytes())
                        assert job["pairing"]["serial_port"] == PAIRING_SERIAL
                        assert job["key"].startswith("linux-ram:COM117:")
                assert f.calls == 8 and f.write_calls == 0 and f.closed == 1
                assert not (local/"a1-consent-v1.dpapi").exists()
                print("PASS real R6 pipe and MCP job, changed UUID rejected before enrollment", flush=True)
        print("PASS no write permits issued", flush=True)
    finally:
        db_path.unlink()
        roaming.rmdir()
        # Only newly created test files with exact known names can be removed.
        if root.exists():
            for sub in root.iterdir():
                if sub.name == "jobs":
                    for job in sub.iterdir():
                        if re.fullmatch(r"a1-[0-9a-f]{32}\.json",job.name):
                            job.unlink()
                elif re.fullmatch("[a-f0-9]{32}",sub.name):
                    for name in ("original.bin","backup.json","state.json"):
                        (sub/name).unlink(missing_ok=True)
                sub.rmdir()
            root.rmdir()
        (local/"maintenance.lock").unlink(missing_ok=True)
        local.rmdir()


if __name__ == "__main__":
    isolated(Path(sys.argv[1]).resolve(), sys.argv[2], Path(sys.argv[3]).resolve() if len(sys.argv)>3 else None,
             "--full" in sys.argv)
