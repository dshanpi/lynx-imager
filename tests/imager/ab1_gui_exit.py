"""Real GUI fail-closed smoke. No valid adapter, port, or grant is ever supplied."""
from pathlib import Path
import json
import os
import subprocess
import sys
import tempfile
import time

exe=Path(sys.argv[1]).resolve(strict=True)
package=Path(sys.argv[2]).resolve(strict=True)
with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as root:
    tmp=Path(root)
    profile=tmp/"profile"
    pair=tmp/"配对 文件.json"
    pair.write_text('{"serial":"COM0"}', encoding="utf-8")
    grant=tmp/"empty.json"
    grant.write_text('{}')
    env=dict(os.environ,WEBVIEW2_USER_DATA_FOLDER=str(profile),
             WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS="--disable-background-networking --disable-component-update --disable-sync")
    for index,flags in enumerate([[],["--ab1-package",package],
                      ["--ab1-package",package,"--ab1-grant",grant,"--ab1-auto"]]):
        result=tmp/f"result {index}.json"
        start=time.monotonic()
        p=subprocess.Popen([exe,"--ab1-pair",pair,"--ab1-result",result,*flags],
                           cwd=tmp,env=env,creationflags=subprocess.CREATE_NO_WINDOW)
        rc=p.wait(timeout=45)
        assert result.exists(),(index,rc,"missing response")
        msg=json.loads(result.read_bytes())
        assert msg==dict(state="failed",error="AB1_PAIR_MISMATCH"),msg
        assert not grant.with_suffix(".spent").exists()
        print("PASS",index,"failed closed; GUI exited",rc,"in",round(time.monotonic()-start,1),"seconds")
        # Tauri on Windows may return 0 on an orderly GUI exit. The fresh JSON
        # above, not the process exit code, is the task result.
        assert rc in (0,2)
    previous=result.read_bytes()
    assert subprocess.run([exe,"--ab1-pair",pair,"--ab1-result",result],env=env,
                          timeout=15,cwd=tmp,creationflags=subprocess.CREATE_NO_WINDOW).returncode==2
    assert result.read_bytes()==previous
    print("PASS existing response protected")
    # A well-formed synthetic pair plus an empty grant must reach the real
    # local verifier, then fail *before* any serial adapter is enumerated.
    synthetic={k:"0"*64 for k in ("cid_sha256","mbr_sha256","data_uuid_sha256","tls_sha256")}
    synthetic.update(serial="COM4096",adapter="SYNTHETIC",sector_size=512,sectors=122142720)
    pair.write_text(json.dumps(synthetic),encoding="utf-8")
    result=tmp/"local-verifier.json"
    p=subprocess.run([exe,"--ab1-pair",pair,"--ab1-result",result,
                      "--ab1-package",package,"--ab1-grant",grant,"--ab1-auto"],
                     cwd=tmp,env=env,timeout=45,creationflags=subprocess.CREATE_NO_WINDOW)
    msg=json.loads(result.read_bytes())
    assert msg==dict(state="failed",error="AB1_GRANT_MISMATCH"),msg
    assert p.returncode in (0,2) and not grant.with_suffix(".spent").exists()
    print("PASS GUI -> packaged Python -> P15 signature verified -> invalid grant blocked, window exited")
