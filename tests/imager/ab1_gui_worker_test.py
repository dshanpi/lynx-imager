"""Exercise the actual packaged worker, using a synthetic, memory-only paired board."""
import hashlib
import json
from pathlib import Path
import struct
import sys
import tempfile
import time

runtime=Path(sys.argv[1]).resolve()
package=Path(sys.argv[2]).resolve()
sys.path.insert(0,str(runtime/"python312.zip"))
from ab1_gui import AB1Error, execute
from a1_bridge import Board

parts=dict(p1=[65536,131072],p2=[262144,2031616],p3=[4456448,117686272],p4=[2293760,2031616])
mbr=bytearray(512)
mbr[440:444]=b"OWRT"
mbr[510:]=b"\x55\xaa"
for i,span in enumerate(parts.values()):
    mbr[450+16*i]=0x83
    struct.pack_into("<II",mbr,454+16*i,*span)
pair=dict(cid_sha256="8"*64,data_uuid_sha256="1"*64,serial="COM218",adapter="fixture",
          sectors=122142720,sector_size=512,tls_sha256="a"*64,
          mbr_sha256=hashlib.sha256(mbr).hexdigest())
verifier=runtime/"lynx-ab1.exe"
log=[]

class Sim:
    # Reuse the *actual* single-grant consumption and handoff code with a fake transport.
    apply=Board.apply
    def __init__(self, p, grant):
        self.s=self
        self.grant=grant
        self.p=p
        log.append("open")
    def close(self):
        log.append("closed")
    def status(self):
        return dict(board="100ask,dshanpi-a1",chip="RK3576",serial=self.p["serial"],baud=1500000,
                    device="mmcblk0",sector_size=512,sectors=122142720,cid_sha256=pair["cid_sha256"],
                    boot_id="572c8c3f-bfe1-400a-a4e0-316093ab8514",status="A A -1",health="healthy",
                    partitions=parts,mbr_hex=mbr.hex(),data_ready=True,authorized=True,
                    data_uuid_sha256=pair["data_uuid_sha256"])
    def guard(self,expected):
        assert expected["current"]=="A" and expected["target"]=="B"
    def verify(self,path,expected):
        self.pending=expected.copy()
        self.hash=expected["sha256"]
        self.guard(expected)
        return {k:expected[k] for k in ("version","payload","sha256")}
    def cmd(self,cmd,*args):
        if "sha256sum" in cmd:
            return self.hash
        if "mkdir" in cmd:
            return ""
        assert "a1-launch applyfw apply" in cmd
        assert self.grant.with_suffix(".spent").exists()
        log.append("handoff")
        return "firmware"


with tempfile.TemporaryDirectory() as tmp:
    root=Path(tmp)
    pf=root/"pair.json"
    gf=root/"once.json"
    pf.write_text(json.dumps(pair))
    def run(action, **options):
        return execute(dict(action=action,pair=str(pf),package=str(package),
                            grant=str(gf),**options), Sim, verifier,lambda **kw:None)
    def reject(code, **options):
        try:
            run("apply",**options)
        except AB1Error as e:
            assert e.code==code,(e.code,code)
        else:
            raise AssertionError("submission was not blocked")
    assert run("status")["status"]["serial"]=="COM218" and log[-1]=="closed"
    preview=run("preview")
    assert preview["root"]=="p4" and preview["board_verified"] and log[-1]=="closed"
    expected=preview["expected"]
    grant={**expected, "expires":time.time()+120}
    for key,bad in (("current","B"),("serial","COM117"),("target","A"),("sha256","b"*64),
                    ("data_uuid_sha256","f"*64),("cid_sha256","2"*64),
                    ("mbr_sha256","4"*64),("boot_id","stale")):
        gf.write_text(json.dumps({**grant,key:bad}))
        reject("AB1_GRANT_MISMATCH",auto=True)
    gf.write_text(json.dumps({**grant,"expires":1}))
    reject("AB1_GRANT_EXPIRED",auto=True)
    gf.write_text(json.dumps(grant))
    reject("AB1_PREVIEW_CHANGED",auto=False)
    assert "handoff" not in log
    result=run("apply",auto=True)
    assert result["accepted"] and result["state"]=="submitted" and result["target"]=="B"
    assert log[-2:]==["handoff","closed"]
    reject("AB1_GRANT_REQUIRED",auto=True)
    assert log.count("handoff")==1
    gf=root/"manual.json"
    gf.write_text(json.dumps(grant))
    assert run("apply",auto=False,preview=expected)["accepted"]
    assert log.count("handoff")==2 and log.count("open")==log.count("closed")
    print("PASS status, preview, COM218, 10 negative grants/preview, single-use auto and manual A -> B, all sessions closed")
