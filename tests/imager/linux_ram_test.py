"""No hardware. A full size, constant-memory pipe exercise plus negative cases."""
import hashlib
import io
import json
from pathlib import Path
import sys
import unittest

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from linux_ro_test import Fixture, HELLO
from lynx_ui_test import LynxUI, PAIRING_SERIAL, UIError, _exchange

BLOCK = bytes([0x56]) * 524288
SHA = hashlib.sha256(BLOCK).hexdigest()
PID = "c" * 32
P2 = dict(partition="p2", offset=134217728, length=2147483648, sha256="a"*64)
P1 = dict(partition="p1", offset=33554432, length=67108864, sha256="b"*64)


class Ram(Fixture):
    def __init__(self, **fields):
        super().__init__()
        self.fields = fields
        self.actions = []

    def attest(self, challenge):
        p = super().attest(challenge)
        p.update(ram_root=True, read_only=False)
        p.update(self.fields)
        return p

    def begin_write(self, permit):
        self.actions.append(permit["operation"])
        return True

    def write_at(self, offset, data):
        if data != BLOCK:
            raise AssertionError("unexpected data")
        self.actions.append(offset)
        return len(data)

    def flush(self):
        self.actions.append("flush")
        return True

    def end_write(self):
        self.actions.append("end")
        return True


def permit(**overrides):
    p = Ram().attest("fixed")
    d = dict(version=1, permit_id=PID, operation="update", boot_id=p["boot_id"],
             cid_sha256=p["cid_sha256"], mbr_sha256=p["mbr_sha256"], backup_id="1"*32,
             plan_sha256="2"*64, ranges=[P2.copy(), P1.copy()])
    d.update(overrides)
    return d


def frame(op, **kwargs):
    return dict(op=op, permit_id=PID, **kwargs)


def stream(items):
    for i, entry in enumerate(items, 1):
        if isinstance(entry, bytes):
            yield entry
        else:
            yield json.dumps(dict(entry, seq=i)).encode()+b"\n"


def exchange(f, *items, ram=True):
    out = io.BytesIO()
    _exchange(f, io.BytesIO(b"".join(stream([HELLO, *items]))), out, ram=ram)
    return [json.loads(row) for row in out.getvalue().splitlines()]


BEGIN = frame("begin_write", permit=permit())
WRITE = frame("write", offset=P2["offset"], length=len(BLOCK), sha256=SHA)


class RAMTests(unittest.TestCase):
    def test_need_explicit_unique_transport(self):
        for args in [dict(linux_ram=Ram()), dict(authorized=True, linux_ram=Ram(), linux_ro=Fixture())]:
            with self.assertRaisesRegex(UIError, "AUTH_REQUIRED"):
                LynxUI(**args)
        with self.assertRaisesRegex(UIError, "RO_REQUEST"):
            exchange(Fixture(), BEGIN, ram=False)

    def test_unsafe_or_read_only_proof_never_opens(self):
        self.assertTrue(exchange(Ram(read_only=True))[0]["attestation"]["read_only"])
        other = "COM114" if PAIRING_SERIAL == "COM117" else "COM117"
        for ro in [True, False]:
            with self.assertRaises(UIError):
                exchange(Ram(read_only=ro, serial_port=other))
        for kw in [dict(read_only=True), dict(read_only=0), dict(no_swap=False), dict(no_rw_mounts=False),
                   dict(p3_unmounted=False), dict(device="/dev/mmcblk1"), dict(boot_id="dead"),
                   dict(ram_root=False), dict(serial_port="COM1"), dict(sectors=1), dict(cid_sha256="0"*64)]:
            f = Ram(**kw)
            with self.assertRaises(UIError):
                exchange(f, BEGIN)
            self.assertEqual(f.actions, [])

    def test_bad_permit_does_not_reach_board(self):
        for bad in [dict(operation="erase"), dict(version=True), dict(permit_id="d"*32), dict(boot_id="other"),
                    dict(cid_sha256="9"*64), dict(mbr_sha256="4"*64), dict(extra=True), dict(ranges=[P2]),
                    dict(ranges=[P1, P2]), dict(ranges=[P2, P1, P1]), dict(ranges=[dict(P2, offset=0), P1]),
                    dict(ranges=[dict(P2, length=P2["length"]+512), P1]), dict(ranges=[P2, dict(P1, sha256="")])]:
            f = Ram()
            with self.assertRaises(UIError):
                exchange(f, frame("begin_write", permit=permit(**bad)))
            self.assertEqual(f.actions, [])

    def test_no_general_write_or_premature_flush(self):
        for items in [[WRITE], [BEGIN, BEGIN], [BEGIN, frame("flush")], [BEGIN, frame("end_write")],
                      [BEGIN, dict(WRITE, permit_id="0"*32)], [BEGIN, dict(WRITE, length=512)],
                      [BEGIN, dict(WRITE, offset=4456448*512)], [BEGIN, dict(WRITE, offset=P1["offset"])],
                      [BEGIN, dict(WRITE, sha256="e"*64), BLOCK], [BEGIN, WRITE, BLOCK[:-1]]]:
            f = Ram()
            with self.assertRaises(UIError):
                exchange(f, *items)
            self.assertIn(f.actions, ([], ["update"]))

    def test_block_ack_and_short_write(self):
        f = Ram()
        ack = exchange(f, BEGIN, WRITE, BLOCK)
        self.assertEqual(ack[-1], dict(WRITE, seq=3, ok=True))
        self.assertEqual(f.actions, ["update", P2["offset"]])
        f.write_at = lambda offset, data: len(data)-1
        with self.assertRaisesRegex(UIError, "SHORT_WRITE"):
            exchange(f, BEGIN, WRITE, BLOCK)
        f.begin_write = lambda p: 1
        with self.assertRaisesRegex(UIError, "DENIED"):
            exchange(f, BEGIN)

    def test_complete_stream_order_and_close(self):
        def digest(length):
            h = hashlib.sha256()
            for _ in range(length//len(BLOCK)):
                h.update(BLOCK)
            return h.hexdigest()

        def requests():
            yield HELLO
            ranges = [dict(r, sha256=digest(r["length"])) for r in (P2, P1)]
            yield frame("begin_write", permit=permit(ranges=ranges))
            for r in ranges:
                for delta in range(0, r["length"], len(BLOCK)):
                    yield dict(WRITE, offset=r["offset"]+delta)
                yield frame("flush")
                if r["partition"] == "p2":
                    for delta in range(0, r["length"], len(BLOCK)):
                        yield dict(op="read", offset=r["offset"]+delta, length=len(BLOCK))
            yield frame("end_write")

        class MemoryPipe:
            headers = iter(stream(requests()))

            def readline(self, limit):
                return next(self.headers, b"")

            def read(self, n):
                if n != len(BLOCK):
                    raise AssertionError("block size")
                return BLOCK

        class Headers(io.BytesIO):
            def write(self, data):
                return len(data) if len(data) == len(BLOCK) else super().write(data)

        f = Ram()
        f.read_at = lambda offset, n: BLOCK
        out = Headers()
        _exchange(f, MemoryPipe(), out, ram=True)
        self.assertEqual(f.actions, ["update", *range(134217728, 2281701376, 524288), "flush",
                                    *range(33554432, 100663296, 524288), "flush", "end"])
        self.assertEqual(json.loads(out.getvalue().splitlines()[-1]),
                         dict(op="end_write", permit_id=PID, seq=8325, ok=True))


def memory_peer():
    # Only for the ignored Rust interop test. Fixed generated bytes, no devices.
    f = Ram()
    f.read_at = lambda offset, n: BLOCK
    _exchange(f, sys.stdin.buffer, sys.stdout.buffer, ram=True)
    if f.actions != ["update", *range(134217728, 2281701376, 524288), "flush",
                     *range(33554432, 100663296, 524288), "flush", "end"]:
        raise AssertionError("unexpected request order")


if __name__ == "__main__" and sys.argv[1:2] == ["--memory-peer"]:
    from unittest.mock import patch
    # In-memory synthetic peer only. No real bridge or executable is created here.
    serial = sys.argv[2] if len(sys.argv) == 3 else PAIRING_SERIAL
    assert serial in ("COM114", "COM117")
    with patch("lynx_ui_test.PAIRING_SERIAL", serial):
        memory_peer()
elif __name__ == "__main__":
    unittest.main()
