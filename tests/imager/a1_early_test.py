"""R6 client contract only. No process, HTTP, UI input, hardware or profile."""
from pathlib import Path
import sys
import unittest
from unittest.mock import MagicMock, patch

HERE = Path(__file__).resolve().parent
if not (HERE / "lynx_ui_test.py").exists():
    sys.path.insert(0, str(HERE.parents[1] / "scripts"))
import a1_ram as client
from lynx_ui_test import LynxUI, PAIRING_SERIAL, UIError, RAM_TOOLS

SID = "a"*32
JOB = "a1-" + "d"*32
GRANT = "b"*32
SCOPE = "7"*64
KEY = "9"*64
ARGS = dict(port="synthetic", product="test")


class R6(unittest.TestCase):
    def setUp(self):
        self.ui = ui = MagicMock()
        ui.__enter__.return_value = ui
        ui.open_mcp.return_value = {"ports":[dict(**ARGS, authorized=True, enabled=True, busy=False)]}
        ui.start_mcp.return_value = {"lan":False}
        self.mcp = ui.connect.return_value.__enter__.return_value
        self.mcp.tools.return_value = RAM_TOOLS
        ui.request_preauthorization.return_value = dict(job_id=JOB)
        self.events = []
        self.target = dict(transport="linux-ram", mode="Linux", session_id=SID,
                           capacity_sectors=122142720, logical_sector_bytes=512, compatible=True,
                           read_only=True, pairing=dict(serial_port=PAIRING_SERIAL, ram_root=True,
                           read_only=True, usb_probed=False), capabilities=dict(write=False),
                           preauthorization=dict(can_remember=True, matched=False, scope_sha256=SCOPE,
                                                 key_spki_sha256=KEY))
        self.audit = dict(matched=True, grant_id=GRANT, scope_sha256=SCOPE, key_spki_sha256=KEY,
                          scope=dict(serial_port=PAIRING_SERIAL),
                          mode="local_preauthorization", original_job=JOB, saved=True,
                          restore_requires_local_confirmation=True)
        self.result = dict(session_id=SID, transport="linux-ram", read_only=True,
                           wrote_device=False, touched=[], authorization=self.audit)
        self.job = dict(job_id=JOB, transport="linux-ram", status="SUCCEEDED", result=self.result)

        def rpc(mcp, method, **kwargs):
            self.events.append(method)
            if method == "lynx_inspect":
                self.assertEqual(kwargs, dict(**ARGS, storage="emmc-user", transport="linux-ram"))
                return self.target
            self.assertEqual(method, "lynx_job")
            self.assertEqual(kwargs, dict(job_id=JOB))
            return self.job

        for mock in [patch.object(client, "LynxUI", return_value=ui), patch.object(client, "call", rpc)]:
            mock.start()
            self.addCleanup(mock.stop)

    def test_read_only_review_and_release_no_write_no_backup(self):
        self.assertEqual(client.preauthorize_only(None, **ARGS), self.audit)
        self.assertEqual(self.events, ["lynx_inspect", "lynx_job"])
        self.ui.request_preauthorization.assert_called_once_with(SID)
        self.assertEqual(self.target["capabilities"], {"write":False})
        self.mcp.call.assert_called_once_with("lynx_partition_cancel", id=SID)
        self.ui.stop_mcp.assert_called_once()

    def test_matched_existing_grant_checked_before_user_code(self):
        self.target["read_only"] = self.target["pairing"]["read_only"] = self.result["read_only"] = False
        self.target["preauthorization"].update(matched=True, can_remember=False, grant_id=GRANT)
        self.audit.update(mode="remembered", saved=False, original_job="a1-old")
        with client.connect(None, **ARGS, preauthorize=True) as (_, target):
            self.assertEqual(self.events, ["lynx_inspect", "lynx_job"])
            self.assertEqual(client.authorization_status(target)["grant_id"], GRANT)
            self.assertFalse(target["capabilities"]["local_confirmation"])

    def test_decline_timeout_and_cancel_never_reach_backup(self):
        for status, code in [("DECLINED","APPROVAL_DECLINED"), ("TIMED_OUT","APPROVAL_TIMEOUT"),
                             ("CANCELLED","CANCELLED")]:
            self.job.update(status=status, error_code=code)
            with self.assertRaisesRegex(UIError, "^A1_" + code + "$"):
                with client.connect(None, **ARGS, preauthorize=True):
                    self.fail("reached client code after " + status)

    def test_no_fallback_to_late_prompt_for_old_or_invalid_records(self):
        for value in (None, {}, {"matched":False, "can_remember":False}):
            self.target["preauthorization"] = value
            with self.assertRaisesRegex(UIError, "PREAUTHORIZATION_UNAVAILABLE"):
                client.preauthorize_only(None, **ARGS)
        self.ui.request_preauthorization.assert_not_called()

    def test_reject_changed_receipt_or_capabilities(self):
        for obj, key, bad in [(self.audit,"matched",False), (self.audit,"original_job","a1-other"),
                              (self.audit,"scope_sha256","d"*64), (self.audit,"key_spki_sha256","1"*64),
                              (self.audit,"scope",dict(serial_port="COM115")),
                              (self.audit,"restore_requires_local_confirmation",False),
                              (self.result,"read_only",False), (self.result,"wrote_device",True),
                              (self.result,"touched",["p2"]), (self.result,"session_id","c"*32)]:
            with patch.dict(obj, {key:bad}), self.assertRaisesRegex(UIError, "PREAUTHORIZATION_MISMATCH"):
                client.preauthorize_only(None, **ARGS)

    def test_default_connect_never_requests_enrollment(self):
        with client.connect(None, **ARGS):
            pass
        self.ui.request_preauthorization.assert_not_called()
        self.assertEqual(self.events, ["lynx_inspect"])

    def test_wrong_serial_never_requests_enrollment(self):
        self.target["pairing"]["serial_port"] = "COM114" if PAIRING_SERIAL == "COM117" else "COM117"
        with self.assertRaisesRegex(UIError, "EXPECTED_A1_RAM"):
            client.preauthorize_only(None, **ARGS)
        self.ui.request_preauthorization.assert_not_called()

    def test_client_can_only_ask_for_review_of_one_live_ram_session(self):
        ui = object.__new__(LynxUI)
        ui._request = MagicMock(return_value={"ticket":{"job_id":JOB}})
        for ui._ram, sid in [(False, SID), (True, JOB), (True, "bad")]:
            with self.assertRaisesRegex(UIError, "A1_PAIRING_REQUIRED"):
                ui.request_preauthorization(sid)
        ui._request.assert_not_called()
        self.assertEqual(ui.request_preauthorization(SID)["job_id"], JOB)
        ui._request.assert_called_once_with("request_preauthorization", session_id=SID)


if __name__ == "__main__":
    unittest.main()
