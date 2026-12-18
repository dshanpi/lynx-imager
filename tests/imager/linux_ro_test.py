"""R3 parent adapter protocol, local fixtures only. Never opens a device or a saved profile."""
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import unittest
from unittest.mock import Mock, patch

HERE = Path(__file__).resolve().parent
if not (HERE / "lynx_ui_test.py").exists():
    sys.path.insert(0, str(HERE.parents[1] / "scripts"))
from lynx_ui_test import LynxUI, UIError, _DataPipes, _exchange
import lynx_ui_test

SECTORS = 122142720
CHALLENGE = "a" * 32
HELLO = {"op": "attest", "seq": 1, "challenge": CHALLENGE}
READ = {"op": "read", "seq": 2, "offset": 512, "length": 512}


class Fixture:
    def __init__(self):
        self.closed = 0
        self.calls = 0

    def attest(self, challenge):
        return dict(challenge=challenge, board="DshanPi-A1", chip="RK3576", serial_port=lynx_ui_test.PAIRING_SERIAL,
                    boot_id="81767770-bedd-4d44-9748-8401e6082cff", cid_sha256="1"*64,
                    mbr_sha256=hashlib.sha256(bytes(512)).hexdigest(), device="/dev/mmcblk0",
                    sector_size=512, sectors=SECTORS, read_only=True, no_rw_mounts=True,
                    p3_unmounted=True, no_swap=True)

    def read_at(self, offset, length):
        self.calls += 1
        return bytes([offset // 512 % 256]) * length

    def close(self):
        self.closed += 1


def run(bridge, *messages):
    stream = io.BytesIO(b"".join(json.dumps(m).encode()+b"\n" for m in messages))
    out = io.BytesIO()
    _exchange(bridge, stream, out)
    out.seek(0)
    return out


class LinuxPipe(unittest.TestCase):
    def test_locked_cache_preserves_result_and_exit_errors_still_fail(self):
        ui = object.__new__(LynxUI)
        ui._child, ui._temp, ui._pipes = Mock(), Mock(), None
        ui._child.poll.return_value = 0
        ui._child.wait.return_value = 0
        with patch("lynx_ui_test.dispose_profile", side_effect=UIError("UI_PROFILE_CLEANUP_FAILED")):
            ui.close()
            self.assertEqual(ui.cleanup_warning, "UI_PROFILE_CLEANUP_FAILED")
            ui._child.wait.return_value = 1
            with self.assertRaisesRegex(UIError, "UI_EXIT_FAILED"):
                ui.close()

    def test_requires_authorization(self):
        with self.assertRaisesRegex(UIError, "AUTH_REQUIRED"):
            LynxUI(linux_ro=Fixture())

    def test_overflow_alignment_short_read_and_replay(self):
        f = Fixture()
        for invalid in [dict(READ, offset=1), dict(READ, length=0), dict(READ, length=1),
                        dict(READ, offset=-512), dict(READ, length=1049088),
                        dict(READ, offset=SECTORS*512), dict(READ, seq=1), dict(READ, op="write"),
                        dict(READ, path="file"), dict(READ, length=512.0), dict(READ, seq=True)]:
            with self.assertRaises(UIError):
                run(f, HELLO, invalid)
        with self.assertRaises(UIError):
            run(f, dict(READ, seq=1))
        self.assertEqual(f.calls, 0)
        f.read_at = lambda off, size: bytes(size-1)
        with self.assertRaisesRegex(UIError, "SHORT_READ"):
            run(f, HELLO, READ)

    def test_challenge_mismatch_and_boot_switch(self):
        f = Fixture()
        f.attest = lambda c: Fixture().attest("b"*32)
        with self.assertRaisesRegex(UIError, "ATTEST"):
            run(f, HELLO)
        f.attest = lambda c: dict(Fixture().attest(c), cid_sha256=c*2)
        with self.assertRaisesRegex(UIError, "CHANGED"):
            run(f, HELLO, dict(HELLO, seq=2, challenge="c"*32))

    @unittest.skipUnless(os.name == "nt", "Windows inherited handles")
    def test_windows_real_pipes_repeated_auth_and_binary_end(self):
        f = Fixture()
        pipes = _DataPipes(f)
        # The child here is a protocol probe, never the LYNX application.
        probe = """
import json, os, hashlib, msvcrt
rd,wr = map(int, os.environ['LYNX_A1_RO_PIPES'].split(','))
src = os.fdopen(msvcrt.open_osfhandle(rd,os.O_RDONLY|os.O_BINARY),'rb')
out = os.fdopen(msvcrt.open_osfhandle(wr,os.O_WRONLY|os.O_BINARY),'wb',buffering=0)
for seq in range(1,8):
    if seq in (1,4,7):
        challenge = format(seq,'032x')
        out.write(json.dumps(dict(op='attest',seq=seq,challenge=challenge)).encode()+b'\\n')
        assert json.loads(src.readline())['attestation']['challenge']==challenge
    else:
        n = 524288 if seq%2 else 1048576
        offset = 122142720*512-n
        out.write(json.dumps(dict(op='read',seq=seq,offset=offset,length=n)).encode()+b'\\n')
        header = json.loads(src.readline())
        data = src.read(n)
        assert header == dict(offset=offset,length=n,seq=seq,sha256=hashlib.sha256(data).hexdigest())
        assert len(data)==n
"""
        proc = pipes.spawn([sys.executable, "-B", "-c", probe], env=dict(os.environ),
                           stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                           stderr=subprocess.PIPE, close_fds=True, creationflags=subprocess.CREATE_NO_WINDOW)
        _, err = proc.communicate(timeout=20)
        pipes.close()
        self.assertEqual(proc.returncode, 0, err)
        self.assertIsNone(pipes.error)
        self.assertEqual(f.calls, 4)
        self.assertEqual(f.closed, 1)


if __name__ == "__main__":
    unittest.main()
