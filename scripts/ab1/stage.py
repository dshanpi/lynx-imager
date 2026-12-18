"""Build the isolated Windows AB1 runtime, without installing or fetching packages."""
import argparse
from hashlib import sha256
from pathlib import Path
import shutil
import subprocess
import sys
import zipfile

import serial

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OUT = ROOT / "src-tauri/resources/runtime/windows-x86_64/ab1"
PY = Path(sys.base_prefix)
LIB = PY / "Lib"


def build(verifier):
    if sys.platform != "win32" or sys.version_info[:2] != (3, 12) or serial.__version__ != "3.5":
        raise SystemExit("Use Windows CPython 3.12 with pyserial 3.5")
    OUT.mkdir(parents=True, exist_ok=True)
    for name in ("python.exe", "python312.dll", "python3.dll", "vcruntime140.dll",
                 "vcruntime140_1.dll", "LICENSE.txt"):
        shutil.copyfile(PY/name, OUT/name)
    for name in ("libcrypto-3.dll", "libssl-3.dll", "libffi-8.dll", "_ctypes.pyd",
                 "_hashlib.pyd", "_ssl.pyd", "_socket.pyd", "_queue.pyd", "select.pyd",
                 "_decimal.pyd", "unicodedata.pyd", "_bz2.pyd", "_lzma.pyd", "pyexpat.pyd"):
        shutil.copyfile(PY/"DLLs"/name, OUT/name)
    shutil.copyfile(verifier, OUT/"lynx-ab1.exe")
    shutil.copyfile(HERE/"pyserial-LICENSE.txt", OUT/"pyserial-LICENSE.txt")
    (OUT/"python312._pth").write_text("python312.zip\n.\n",encoding="ascii")
    with zipfile.ZipFile(OUT/"python312.zip","w",zipfile.ZIP_DEFLATED) as z:
        for file in LIB.glob("*.py"):
            z.write(file, file.name)
        for package in ("collections", "concurrent", "ctypes", "email", "encodings", "http",
                        "importlib", "json", "logging", "re", "urllib", "xml", "zipfile"):
            for file in (LIB/package).rglob("*.py"):
                z.write(file, file.relative_to(LIB).as_posix())
        for name in ("__init__", "serialutil", "serialwin32", "win32", "tools/__init__",
                     "tools/list_ports", "tools/list_ports_common", "tools/list_ports_windows"):
            z.write(Path(serial.__file__).parent/(name+".py"), "serial/"+name+".py")
        for file in (HERE/"ab1_gui.py", HERE/"a1_bridge.py", HERE.parent/"lynx_ab1.py"):
            z.write(file, file.name)
    # Import-only test; no Board instance, port listing, or network calls.
    subprocess.run([OUT/"python.exe", "-I", "-B", "-S", "-c",
                    "import ab1_gui, lynx_ab1, a1_bridge, ssl, serial; assert serial.__version__=='3.5'"],
                   cwd=OUT, check=True)
    files = sorted(p for p in OUT.iterdir() if p.is_file() and p.name != 'runtime.sha256')
    (OUT/"runtime.sha256").write_text("".join(
        sha256(p.read_bytes()).hexdigest()+" "+p.name+"\n" for p in files), encoding="ascii")
    print("AB1 verifier", sha256(verifier.read_bytes()).hexdigest())


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("verifier", type=Path)
    build(p.parse_args().verifier)
