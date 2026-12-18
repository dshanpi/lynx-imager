"""Offline only. Run with the portable directory and one public signed .a1up."""
from copy import deepcopy
import hashlib
import json
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

PORTABLE = Path(sys.argv.pop(1)).resolve()
IMAGE = Path(sys.argv.pop(1)).resolve()
sys.path.insert(0, str(PORTABLE/"python312.zip" if (PORTABLE/"python312.zip").exists() else PORTABLE))
from lynx_ab1 import AB1 as Client, AB1Error


def AB1(board):
    return Client(board, PORTABLE/"lynx-ab1.exe")

PARTS = dict(p1=[65536, 131072], p2=[262144, 2031616],
             p3=[4456448, 117686272], p4=[2293760, 2031616])


def mbr(parts):
    buf = bytearray(512)
    buf[440:444] = b"OWRT"
    buf[510:] = b"\x55\xaa"
    for name, span in parts.items():
        pos = 446 + 16 * (int(name[1]) - 1)
        buf[pos+4] = 0x83
        struct.pack_into("<II", buf, pos+8, *span)
    return buf.hex()


class SimulatedBoard:
    """No file, serial, network or hardware access. Simulates only the protocol."""
    def __init__(self):
        self.state = dict(board="100ask,dshanpi-a1", chip="RK3576", serial="COM117",
                          baud=1500000, device="mmcblk0", sector_size=512,
                          sectors=122142720, cid_sha256="1"*64, data_uuid_sha256="2"*64,
                          boot_id="83962c11-7777-432e-b836-a33fa85d6779",
                          mbr_hex=mbr(PARTS), partitions=deepcopy(PARTS), status="B B -1",
                          health="healthy", data_ready=True, authorized=True)
        self.staged = None
        self.calls = []
        self.grant = False

    def status(self):
        return deepcopy(self.state)

    def verify(self, path, expected):
        assert Path(path) == IMAGE
        assert expected["mbr_sha256"] == hashlib.sha256(bytes.fromhex(self.state["mbr_hex"])).hexdigest()
        assert expected["current"] == expected["confirmed"] != expected["target"]
        self.staged = expected
        return {k: expected[k] for k in ("sha256", "version", "payload")}

    def apply(self, expected):
        self.calls.append(expected)
        if not self.grant or expected != self.staged:
            raise ValueError("private transport detail")
        self.state["status"] = self.state["status"][:-2] + str(int(expected["target"] == "B"))
        return {"accepted": True}


class AB1Tests(unittest.TestCase):
    def setUp(self):
        self.board = SimulatedBoard()
        self.client = AB1(self.board)

    def test_package(self):
        m = self.client.inspect(IMAGE)
        self.assertEqual(m["board"], "100ask,dshanpi-a1:ab1")
        self.assertEqual(m["size"], IMAGE.stat().st_size)
        with IMAGE.open("rb") as f:
            self.assertEqual(m["sha256"], hashlib.file_digest(f, "sha256").hexdigest())
        self.assertEqual(m["signature"], "Ed25519")
        self.assertIsNone(self.board.staged)

    def test_both_directions(self):
        for active, target, part, bank in [("B", "A", "p2", 2112), ("A", "B", "p4", 2144)]:
            board = SimulatedBoard()
            board.state["status"] = f"{active} {active} -1"
            client = AB1(board)
            plan = json.loads(json.dumps(client.plan(IMAGE)))
            self.assertEqual(plan["target"], target)
            self.assertEqual(plan["root"], part)
            self.assertEqual(plan["bank_start_mib"], bank)
            self.assertIn("p1", plan["preserve"])
            self.assertIn("p3", plan["preserve"])
            self.assertEqual(plan["status"]["standby"], target)
            self.assertTrue(plan["board_verified"])
            self.assertFalse(board.calls)
            board.grant = True
            self.assertEqual(client.apply(IMAGE, plan)["state"], "submitted")
            self.assertEqual(client.outcome(plan)["phase"], "pending_trial")
            with self.assertRaisesRegex(AB1Error, "AB1_STATUS_ONLY"):
                client.apply(IMAGE, plan)
            self.assertEqual(len(board.calls), 1)
            board.state.update(status=f"{target} {active} -1", health="checking",
                               boot_id="83962c11-7777-432e-b836-a33fa85d6780")
            self.assertEqual(client.outcome(plan)["phase"], "trial_running")
            board.state.update(status=f"{target} {target} -1", health="healthy")
            self.assertEqual(client.outcome(plan)["phase"], "slot_confirmed")
            board.state.update(status=f"{active} {active} -1")
            self.assertEqual(client.outcome(plan)["phase"], "original_slot_or_fallback")
            board.state["cid_sha256"] = "9"*64
            with self.assertRaisesRegex(AB1Error, "AB1_DEVICE_CHANGED"):
                client.outcome(plan)

    def test_legacy_and_bad_layouts(self):
        old = dict(PARTS, p2=[262144, 4194304])
        del old["p4"]
        for change in [dict(mbr_hex=mbr(old)), dict(mbr_hex="cc"*512),
                       dict(partitions=dict(PARTS, p3=[4456448, 1])),
                       dict(partitions=old), dict(sectors=122142721),
                       dict(chip="RK3588"), dict(serial="COM0"), dict(serial="COM01"),
                       dict(serial="COM4097"), dict(serial="COM9 "), dict(baud=115200),
                       dict(device="mmcblk1"), dict(status="B B -1\nA A -1"),
                       dict(status="A B 2"), dict(boot_id=""), dict(cid_sha256="0"*64),
                       dict(authorized=1), dict(unexpected="ignored?")]:
            with self.subTest(keys=list(change)):
                board = SimulatedBoard()
                board.state.update(change)
                with self.assertRaises(AB1Error):
                    AB1(board).plan(IMAGE)
                self.assertIsNone(board.staged)

    def test_block_before_staging(self):
        for change in [dict(status="B B 0"), dict(status="A A 1"), dict(status="A B -1"),
                       dict(health="failed"), dict(data_ready=False), dict(authorized=False)]:
            board = SimulatedBoard()
            board.state.update(change)
            client = AB1(board)
            self.assertTrue(client.status()["blocked_by"])
            with self.assertRaises(AB1Error):
                client.plan(IMAGE)
            self.assertIsNone(board.staged)

    def test_tampered_package(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "bad.a1up"
            with IMAGE.open("rb") as f:
                header = f.read(4096)
            # Sparse content, same length. Use a temporary test capsule only.
            with path.open("wb") as f:
                f.write(header)
                f.truncate(IMAGE.stat().st_size)
            with self.assertRaisesRegex(AB1Error, "AB1_FORMAT"):
                self.client.inspect(path)
            with path.open("r+b") as f:
                for pos, mark in [(4096+56, b"ARM\x64"), (4096+23*2**20, bytes.fromhex("d00dfeed")),
                                  (4096+24*2**20, b"hsqs")]:
                    f.seek(pos)
                    f.write(mark)
            with self.assertRaisesRegex(AB1Error, "AB1_DIGEST"):
                self.client.inspect(path)
            with path.open("r+b") as f:
                f.seek(4032)
                f.write(bytes([header[4032] ^ 1]))
            with self.assertRaisesRegex(AB1Error, "AB1_SIGNATURE"):
                self.client.inspect(path)
            with path.open("r+b") as f:
                f.write(b"A1FW0001")
            with self.assertRaisesRegex(AB1Error, "AB1_MAGIC"):
                self.client.inspect(path)
            with self.assertRaisesRegex(AB1Error, "AB1_CAPSULE_REQUIRED"):
                self.client.inspect(path.with_suffix(".img"))

    def test_backend_disagrees(self):
        original = self.board.verify
        def changed(path, expected):
            self.board.state["authorized"] = False
            return original(path, expected)
        self.board.verify = changed
        with self.assertRaisesRegex(AB1Error, "AB1_STATE_CHANGED"):
            self.client.plan(IMAGE)
        self.board.state["authorized"] = True
        self.board.verify = lambda *args: {"sha256": "0"*64}
        with self.assertRaisesRegex(AB1Error, "AB1_BOARD_VERIFY_MISMATCH"):
            self.client.plan(IMAGE)
        self.assertFalse(self.board.calls)

    def test_plan_is_immutable_and_expires(self):
        plan = self.client.plan(IMAGE)
        plan["expected"]["target"] = "B"
        with self.assertRaisesRegex(AB1Error, "AB1_PLAN_MISMATCH"):
            self.client.apply(IMAGE, plan)
        with self.assertRaisesRegex(AB1Error, "AB1_NO_PLAN"):
            self.client.apply(IMAGE, plan)
        plan = self.client.plan(IMAGE)
        with patch("lynx_ab1.time.monotonic", return_value=10**15):
            with self.assertRaisesRegex(AB1Error, "AB1_EXPIRED"):
                self.client.apply(IMAGE, plan)
        self.assertFalse(self.board.calls)

    def test_recheck_before_apply(self):
        plan = self.client.plan(IMAGE)
        self.board.state["data_uuid_sha256"] = "c"*64
        with self.assertRaisesRegex(AB1Error, "AB1_STATE_CHANGED"):
            self.client.apply(IMAGE, plan)
        self.assertFalse(self.board.calls)

    def test_lost_ack_no_retry(self):
        plan = self.client.plan(IMAGE)
        def lost_ack(expected):
            self.board.calls.append(expected)
            raise ConnectionError("private transport detail")
        self.board.apply = lost_ack
        with self.assertRaisesRegex(AB1Error, "^AB1_APPLY_UNKNOWN$"):
            self.client.apply(IMAGE, plan)
        with self.assertRaisesRegex(AB1Error, "AB1_STATUS_ONLY"):
            self.client.plan(IMAGE)
        self.assertEqual(self.client.status()["current"], "B")
        self.assertEqual(len(self.board.calls), 1)

    def test_no_raw_operations(self):
        for op in ("flash", "switch", "commit", "reboot", "write", "erase", "apply"):
            out = subprocess.run([PORTABLE / "lynx-ab1.exe", op], capture_output=True)
            self.assertNotEqual(out.returncode, 0)
            self.assertEqual(json.loads(out.stdout)["error"], "AB1_UNSUPPORTED_COMMAND")


if __name__ == "__main__":
    unittest.main(verbosity=2)
