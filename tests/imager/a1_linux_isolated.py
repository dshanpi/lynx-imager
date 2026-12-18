"""Optional full transport exercise, only for a DIFFERENT, disposable app identifier.
Compile the same R3 test host with an unused com.dshanpi.lynx-offline-r3-<16 hex>
identifier. Never run an installed or normally identified build with these fixtures.
Usage: python -B a1_linux_isolated.py <exe> <isolated-identifier> <signed-test-img> [--full | --late-change]
"""
import hashlib
import json
import os
from pathlib import Path
import re
import sqlite3
import struct
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "scripts"))
from a1_linux_backup import backup, call, wait
from lynx_ui_test import LynxUI, UIError
from linux_ro_test import Fixture, SECTORS

P3 = 4456448 * 512
CAP = SECTORS * 512
BLOCK = 524288
PORT = "OFFLINE-USB8"
PRODUCT = "OFFLINE-A1"
# Independently calculated using hashlib and 8 MiB zero runs between the
# synthetic 2 KiB ext4 header and the final 0x99 sentinel.
EXPECTED = "77dd1fe1509d7368ba4a4130eee705d1c2daba3b02d8ec39a8005f230fad1737"


class Synthetic(Fixture):
    def __init__(self, image, fail=None):
        super().__init__()
        self.image = image
        self.fail = fail
        self.offset = 0
        self.proofs = 0
        self.zero = bytes(BLOCK)
        self.mbr = bytearray(512)
        self.mbr[440:444] = b"OWRT"
        self.mbr[510:] = b"\x55\xaa"
        for i, (a,b) in enumerate(((65536,196608),(262144,4456448),(4456448,SECTORS))):
            off = 446 + 16*i
            self.mbr[off+4] = 0x83
            struct.pack_into("<II", self.mbr, off+8, a, b-a)

    def attest(self, challenge):
        self.proofs += 1
        v = super().attest(challenge)
        v["mbr_sha256"] = hashlib.sha256(self.mbr).hexdigest()
        if self.fail == "unsafe":
            v["read_only"] = False
        if self.fail == "late" and self.offset == CAP:
            v["p3_unmounted"] = False
        return v

    def read_at(self, offset, length):
        self.calls += 1
        if length >= BLOCK:
            if offset != self.offset or length != BLOCK:
                raise AssertionError("lost continuity")
            self.offset += length
            if offset == 2*BLOCK:
                if self.fail == "fill":
                    return b"\xcc"*length
                if self.fail == "short":
                    return bytes(length-1)
        if offset < P3:
            self.image.seek(offset)
            data = self.image.read(length)
            return bytes(self.mbr)+data[512:] if offset == 0 else data
        if offset == P3:
            if length == 2048:
                fs = bytearray(length)
                fs[1080:1082] = b"\x53\xef"
                fs[1120] = 0x40
                fs[1128] = 1
                fs[1144:1150] = b"A1DATA"
                return bytes(fs)
            # Keep the synthetic filesystem signature identical to the small probe.
            return self.read_at(P3, 2048) + bytes(length-2048)
        if offset+length == CAP:
            return bytes(length-1)+b"\x99"
        return self.zero


def main(exe, app_id, image, full=False, late=False):
    if not re.fullmatch(r"com\.dshanpi\.lynx-offline-r3-[a-f0-9]{12,20}", app_id):
        raise RuntimeError("isolated app id required")
    if app_id.encode() not in exe.read_bytes() or image.stat().st_size != P3:
        raise RuntimeError("isolated executable and public test image required")
    # Create our own new, disposable SQLite and backup locations, never reuse any data.
    local = Path(os.environ["LOCALAPPDATA"]) / (app_id+".a1-ui-test")
    roaming = Path(os.environ["APPDATA"]) / app_id
    local.mkdir()
    roaming.mkdir()
    database = roaming / "imager-station.sqlite"
    location = "PCIROOT(0)#PCI(1400)#USBROOT(0)#USB(8)"
    config = dict(recipes={PRODUCT: dict(name=PRODUCT, model="RK3576", chipModel="RK3576",
                                         medium="eMMC", kind="openrockcli", image="", options=None,
                                         deviceId=None)},
                  ports={PORT: dict(enabled=True, agentFlash=True, agentBind=False, selected=PRODUCT,
                                    routes={PRODUCT:"0:"+location}, physical="location:"+location.lower())})
    db = sqlite3.connect(database)
    db.executescript("CREATE TABLE settings(id INTEGER PRIMARY KEY,data TEXT NOT NULL);"
                     "CREATE TABLE jobs(port TEXT,finished INTEGER);")
    def save():
        db.execute("INSERT OR REPLACE INTO settings VALUES (1,?)", (json.dumps(config),))
        db.commit()
    save()
    root = local/"a1-partition-backups"
    params = dict(port=PORT, product=PRODUCT, transport="linux-ro", storage="emmc-user")
    try:
        with image.open("rb") as handle:
            for failure in (["late"] if late else ["unsafe","short","fill","revoke"]):
                f = Synthetic(handle, failure)
                with LynxUI(exe, authorized=True, linux_ro=f) as ui:
                    ui.ready()
                    ui.open_mcp()
                    ui.start_mcp()
                    with ui.connect() as mcp:
                        assert mcp.call("lynx_detect",port=PORT).get("isError")
                        assert mcp.call("lynx_inspect",port=PORT,product=PRODUCT).get("isError")
                        assert mcp.call("lynx_inspect",**dict(params,port="none")).get("isError")
                        assert f.calls == 0
                        if failure == "unsafe":
                            assert mcp.call("lynx_inspect",**params).get("isError") and f.calls == 0
                            print("PASS negative unsafe",flush=True)
                            continue
                        t = call(mcp, "lynx_inspect", **params)
                        assert t["mode"] == "Linux" and t["capabilities"]["read_lba"] is None
                        assert Path(t["backup_directory"]) == root
                        sid = t["session_id"]
                        assert mcp.call("lynx_backup", session_id=sid, partition=3).get("isError")
                        if failure == "revoke":
                            config["ports"][PORT]["agentFlash"] = False
                            save()
                        task = call(mcp, "lynx_backup", session_id=sid)
                        try:
                            def progress_late(state):
                                if late and state.get("done_bytes",0) > 0 and state.get("total_bytes",0) == CAP-P3:
                                    print("late-change synthetic p3", state["done_bytes"], flush=True)
                            wait(mcp, task, progress_late)
                            raise AssertionError("accepted failed backup")
                        except UIError as e:
                            assert e.ui["status"] == "FAILED"
                            if failure == "revoke":
                                assert f.offset == 0
                                config["ports"][PORT]["agentFlash"] = True
                                save()
                            elif failure == "fill":
                                assert "LINUX_RO_FILL" in e.ui["error"]
                            elif failure == "late":
                                assert f.offset == CAP and ui.linux_ro_error == "LINUX_RO_CHANGED"
                                assert not list(root.glob("*/backup.json"))
                            else:
                                assert ui.linux_ro_error == "LINUX_RO_SHORT_READ"
                        assert not list(root.glob("*/original.bin"))
                    ui.stop_mcp()
                assert f.closed == 1
                print("PASS negative",failure,flush=True)
            if late:
                return
            f = Synthetic(handle)
            start = time.monotonic()
            log = [None]
            def progress(state):
                key = (state["stage"], state.get("done_bytes",0)//(4*1024**3))
                if key != log[0]:
                    print("synthetic",key[0],state.get("done_bytes"),state.get("total_bytes"),
                          "elapsed",round(time.monotonic()-start),flush=True)
                    log[0] = key
            report = backup(f, port=PORT, product=PRODUCT, image=str(image)+".gz",
                            exe=exe, progress=progress, preview_only=not full)
            assert report["plan"]["transport"] == "linux-ro" and f.closed == 1
            if report.get("cleanup_warning"):
                print("temporary cache warning",report["cleanup_warning"],flush=True)
            print("PASS synthetic inspect and signed .img.gz plan",flush=True)
            if full:
                result = report["backup"]
                assert f.offset == CAP and result["p3"] == "hash_only"
                folder = root/result["backup_id"]
                assert (folder/"original.bin").stat().st_size == P3
                assert {p.name for p in folder.iterdir()} == {"original.bin","backup.json","state.json"}
                assert result["p3_sha256"] == EXPECTED
                print("PASS synthetic backup persisted after exit, p3 digest matched",CAP-P3,
                      "bytes, attestations", f.proofs,"elapsed",round(time.monotonic()-start),flush=True)
    finally:
        db.close()
        # Delete only our fresh, designated test files, fail if anything unexpected exists.
        database.unlink()
        roaming.rmdir()
        if root.exists():
            for sub in root.iterdir():
                if sub.name == "jobs":
                    for p in sub.glob("a1-*.json"):
                        p.unlink()
                elif re.fullmatch("[0-9a-f]{32}",sub.name):
                    for name in ("original.bin","backup.json","state.json"):
                        (sub/name).unlink(missing_ok=True)
                else:
                    raise RuntimeError("unexpected test artifact")
                sub.rmdir()
            root.rmdir()
        local.rmdir()


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("run with Python assertions enabled")
    main(Path(sys.argv[1]).resolve(),sys.argv[2],Path(sys.argv[3]).resolve(),
         "--full" in sys.argv,"--late-change" in sys.argv)
