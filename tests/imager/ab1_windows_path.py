"""Exercise the bundled interpreter exactly as launched from a Tauri resource_dir."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile

runtime = Path(sys.argv[1]).resolve()
firmware = Path(sys.argv[2]).resolve(strict=True)
probe = r'''
from pathlib import Path
from lynx_ab1 import AB1, AB1Error, _local
import sys
assert sys.executable.startswith("\\\\?\\") == (sys.argv[1]=="verbatim"),sys.executable
verifier=Path(sys.executable).with_name("lynx-ab1.exe")
client=AB1(None, verifier)
data=client.inspect(sys.argv[2])
assert data['board']=="100ask,dshanpi-a1:ab1"
for bad in (r"\\?\UNC\host\share\payload.a1up", r"\\host\share\payload.a1up",
            r"\\.\PhysicalDrive0", r"\\?\GLOBALROOT\Device\Harddisk0",
            r"\\?\Volume{00}\file", r"C:\dir\x:stream", r"\\?\F:\img:stream",
            r"C:\COM1", r"C:\NUL.a1up",r"\\?\F:\abc\..\x",r"\\?\C:\bad. \file"):
    try:
        _local(bad)
    except AB1Error as err:
        assert err.code=="AB1_LOCAL_FILE"
    else:
        raise AssertionError(bad)
print("PASS",sys.argv[1],data["version"],data["sha256"],"11 rejected path forms")
'''
with tempfile.TemporaryDirectory() as temp:
    pair=Path(temp)/"pair.json"
    grant=Path(temp)/"invalid.json"
    data={k:"0"*64 for k in ("cid_sha256","mbr_sha256","data_uuid_sha256","tls_sha256")}
    data.update(serial="COM4096",adapter="SYNTHETIC",sector_size=512,sectors=122142720)
    pair.write_text(json.dumps(data))
    grant.write_text("{}")
    for mode,prefix in [("normal",""),("verbatim","\\\\?\\")]:
        exe=prefix+str(runtime/"python.exe")
        args=[exe,"-I","-B","-S"]
        subprocess.run([*args,"-c",probe,mode,prefix+str(firmware)],cwd=runtime,check=True)
        req=dict(action="apply",pair=str(pair),grant=str(grant),package=str(firmware),auto=True)
        # This fails after local signature verification, before Board is constructed.
        output=subprocess.check_output([*args,"-m","ab1_gui"],input=json.dumps(req).encode(),cwd=runtime)
        assert [json.loads(line) for line in output.splitlines()]==[
            dict(stage="signature"),dict(state="failed",error="AB1_GRANT_MISMATCH")], output
        print("PASS",mode,"packaged worker reached grant check, no device access")
