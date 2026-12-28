"""DR-AUTO-04: synthetic provider and status checks, no live pings or secrets."""
import contextlib
import importlib.util
import io
from pathlib import Path
import subprocess
import unittest
from unittest.mock import Mock, patch

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("alerts", ROOT / "ops/backup/managed-alerts.py")
alerts = importlib.util.module_from_spec(spec)
spec.loader.exec_module(alerts)
CHECKS = {name: "11111111-2222-4333-8444-" + str(i).zfill(12)
          for i, name in enumerate(alerts.COMPONENTS, 1)}
CONFIG = "".join("TOR_DR_HC_" + name + "=" + value + "\n"
                 for name, value in CHECKS.items()).encode("ascii")
ALL_OK = {name: "OK" for name in alerts.COMPONENTS}


class ManagedAlerts(unittest.TestCase):
    def test_strict_enrollment_requires_distinct_fixed_checks(self):
        self.assertEqual(alerts.parse(CONFIG), CHECKS)
        for raw in (
            CONFIG.replace(CHECKS["HOST"].encode(), CHECKS["CONFIG"].encode()),
            CONFIG.replace(CHECKS["HOST"].encode(), b"https://unapproved.example"),
            CONFIG.replace(CHECKS["HOST"].encode(), b"00000000-0000-0000-0000-000000000000"),
            CONFIG.replace(CHECKS["HOST"].encode(), b"$(touch /tmp/unsafe)"),
            CONFIG + b"OTHER=unknown\n",
            b"\n".join(CONFIG.splitlines()[1:]),
            CONFIG + CONFIG,
        ):
            with self.subTest(raw=raw):
                with self.assertRaises(alerts.backup.Refused):
                    alerts.parse(raw)

    def test_legacy_six_checks_still_deliver_and_report_missing_release(self):
        raw = b"\n".join(line for line in CONFIG.splitlines()
                         if not line.startswith(b"TOR_DR_HC_RELEASE="))
        enrolled = alerts.parse(raw)
        self.assertEqual(set(enrolled), set(alerts.REQUIRED_COMPONENTS))
        with patch.object(alerts, "ping", return_value=True) as ping, \
             contextlib.redirect_stdout(io.StringIO()) as out:
            self.assertEqual(alerts.deliver(enrolled, ALL_OK), 1)
            self.assertEqual(ping.call_count, 6)
            self.assertIn("component=RELEASE state=BLOCKED delivery=NOT_ENROLLED",
                          out.getvalue())

    def test_absent_or_invalid_config_does_not_observe_or_send(self):
        with patch.object(alerts.os, "umask"), \
             patch.object(alerts.os, "geteuid", return_value=0), \
             patch.dict(alerts.os.environ, {}, clear=True), \
             patch.object(alerts.sys, "argv", ["managed-alerts.py"]), \
             patch.object(alerts, "observations") as observe, \
             patch.object(alerts, "deliver") as deliver:
            with patch.object(alerts.os.path, "lexists", return_value=False):
                with self.assertRaisesRegex(alerts.backup.Refused, "not_configured"):
                    alerts.main()
            with patch.object(alerts.os.path, "lexists", return_value=True), \
                 patch.object(alerts.backup, "read_file", return_value=b"bad"):
                with self.assertRaises(alerts.backup.Refused):
                    alerts.main()
            observe.assert_not_called()
            deliver.assert_not_called()

    def test_status_contract_fails_closed(self):
        good = b"CONFIG=OK\nPOSTGRES=STALE\nLOCAL_EVIDENCE_ONLY remote_restore_not_proved\n"
        names = ("CONFIG", "POSTGRES")
        self.assertEqual(alerts.decode_status(good, 1, names),
                         {"CONFIG": "OK", "POSTGRES": "STALE"})
        for raw, code in ((good, 0), (good + b"untrusted\n", 1),
                          (good.replace(b"POSTGRES=STALE", b"CONFIG=OK"), 1),
                          (good.replace(b"STALE", b"unknown"), 1),
                          (b"CONFIG=OK\n", 0), (good, -9)):
            with self.subTest(raw=raw, code=code):
                with self.assertRaises(alerts.backup.Refused):
                    alerts.decode_status(raw, code, names)
        with patch.object(alerts, "run", side_effect=subprocess.TimeoutExpired("status", 15)):
            self.assertEqual(alerts.read_status("managed-objects.py", names),
                             {name: "BLOCKED" for name in names})

    def test_failed_or_disabled_unit_is_unhealthy(self):
        timer = {"LoadState": "loaded", "ActiveState": "active", "UnitFileState": "enabled"}
        service = {"LoadState": "loaded", "ActiveState": "inactive", "Result": "success"}
        with patch.object(alerts, "properties", side_effect=[timer, service]):
            self.assertTrue(alerts.schedule_ok("tor-managed-backup"))
        for t, s in (({**timer, "UnitFileState": "disabled"}, service),
                     ({**timer, "ActiveState": "inactive"}, service),
                     (timer, {**service, "Result": "exit-code"}),
                     (timer, {**service, "ActiveState": "failed"})):
            with patch.object(alerts, "properties", side_effect=[t, s]):
                self.assertFalse(alerts.schedule_ok("tor-managed-backup"))

    def test_healthy_host_does_not_hide_failed_backup_group(self):
        with patch.object(alerts, "read_status",
                          side_effect=lambda _, names: {n: "OK" for n in names}), \
             patch.object(alerts, "schedule_ok",
                          side_effect=lambda name: name != "tor-managed-objects"):
            state = alerts.observations()
            self.assertEqual(state["HOST"], "OK")
            self.assertEqual(state["CONFIG"], "OK")
            self.assertEqual(state["POSTGRES"], "OK")
            self.assertEqual(state["S3_COPY"], "BLOCKED")
            self.assertEqual(state["S3_VERIFY"], "BLOCKED")
            self.assertEqual(state["PITR_HEALTH"], "OK")

    def test_fixed_tls_destination_and_actual_ok_response(self):
        identity = CHECKS["HOST"]
        for code, body, expected in ((200, b"OK", True),
                                     (200, b"OK (not found)", False),
                                     (200, b"OK (rate limited)", False),
                                     (302, b"OK", False),
                                     (500, b"OK", False)):
            with self.subTest(code=code, body=body):
                conn = Mock()
                conn.getresponse.return_value.status = code
                conn.getresponse.return_value.read.return_value = body
                with patch.object(alerts.http.client, "HTTPSConnection", return_value=conn) as https:
                    self.assertEqual(alerts.ping(identity, False), expected)
                    self.assertEqual(https.call_args.args, ("hc-ping.com",))
                    self.assertIsNotNone(https.call_args.kwargs["context"])
                    self.assertEqual(conn.request.call_args.args, ("POST", "/" + identity + "/fail"))
                    self.assertEqual(conn.request.call_args.kwargs["body"], b"")
                    conn.close.assert_called_once()
        with patch.object(alerts.http.client, "HTTPSConnection") as https:
            with self.assertRaises(alerts.backup.Refused):
                alerts.ping("https://unapproved.example", True)
            https.assert_not_called()

    def test_all_signals_attempted_and_logs_exclude_tokens_and_errors(self):
        state = {**ALL_OK, "CONFIG": "STALE", "S3_COPY": "BLOCKED"}
        attempts = []
        def send(identity, success):
            attempts.append((identity, success))
            if identity == CHECKS["HOST"]:
                raise OSError("secret provider error " + identity)
            return True
        with patch.object(alerts, "ping", side_effect=send), \
             contextlib.redirect_stdout(io.StringIO()) as out:
            self.assertEqual(alerts.deliver(CHECKS, state), 1)
        self.assertEqual(len(attempts), len(CHECKS))
        self.assertIn((CHECKS["CONFIG"], False), attempts)
        self.assertIn((CHECKS["S3_COPY"], False), attempts)
        self.assertIn((CHECKS["POSTGRES"], True), attempts)
        self.assertIn("component=HOST state=OK delivery=FAILED", out.getvalue())
        self.assertIn("component=CONFIG state=STALE delivery=OK", out.getvalue())
        for value in CHECKS.values():
            self.assertNotIn(value, out.getvalue())
        self.assertNotIn("secret provider error", out.getvalue())

    def test_timer_is_independent_and_default_provisioned(self):
        timer = (ROOT / "ops/backup/tor-managed-backup-alerts.timer").read_text()
        service = (ROOT / "ops/backup/tor-managed-backup-alerts.service").read_text()
        self.assertIn("OnCalendar=*-*-* *:00/5:00", timer)
        self.assertIn("Persistent=true", timer)
        self.assertNotIn("tor-web.service", service)
        self.assertNotIn("postgresql@", service)
        self.assertNotIn("Requires=", service)
        self.assertIn("tor-managed-backup-alerts.timer",
                      (ROOT / "ops/backup/provision.py").read_text())


if __name__ == "__main__":
    unittest.main()
