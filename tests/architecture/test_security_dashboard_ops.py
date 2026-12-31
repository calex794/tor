"""Synthetic Fail2ban data; no root, real sockets or live database."""
import importlib.util
import ipaddress
from pathlib import Path
import sqlite3
import unittest

ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location(
    "dashboard_ops", ROOT / "ops/security/dashboard-ops.py")
ops = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(ops)


class Fail2banDashboard(unittest.TestCase):
    def test_status_and_duration_snapshots(self):
        raw = """Status for the jail: tor-wordpress
|- Filter
|  |- Currently failed: 0
|  |- Total failed:     4
`- Actions
   |- Currently banned: 2
   |- Total banned:     14
   `- Banned IP list: 192.0.2.1 2001:db8::17"""
        counters, addresses = ops.status(raw)
        self.assertEqual(counters, {"currently_failed": 0, "total_failed": 4,
                                    "currently_banned": 2, "total_banned": 14})
        self.assertEqual(addresses, {ipaddress.ip_address("192.0.2.1"),
                                     ipaddress.ip_address("2001:db8::17")})
        durations = ("192.0.2.1 \t2026-12-01 10:00:00 + 604800 = 2026-12-08 10:00:00\n"
                     "2001:db8::17 \t2026-12-01 10:00:00 + 86400 = 2026-12-02 10:00:00")
        counts = ops.duration_counts(durations, addresses)
        self.assertEqual(counts["1"], 1)
        self.assertEqual(counts["7"], 1)
        self.assertEqual(sum(counts.values()), 2)
        self.assertNotIn("192.0.2.1", repr(counts))
        self.assertIsNone(ops.duration_counts(durations.replace("192.0.2.1", "192.0.2.2"),
                                              addresses))
        self.assertIsNone(ops.duration_counts("corrupt", addresses))
        self.assertEqual(sum(ops.duration_counts("", set()).values()), 0)
        with self.assertRaises(ValueError):
            ops.status(raw.replace("tor-wordpress", "sshd"))

    def test_history_is_half_open_and_jail_specific(self):
        with sqlite3.connect(":memory:") as connection:
            connection.execute("CREATE TABLE bans (jail TEXT, timeofban INTEGER, bancount INTEGER)")
            connection.executemany("INSERT INTO bans VALUES (?,?,?)", [
                ("tor-wordpress", 99, 1),
                ("tor-wordpress", 100, 1),
                ("tor-wordpress", 120, 4),
                ("tor-wordpress", 200, 1),
                ("sshd", 130, 9),
            ])
            self.assertEqual(ops.db_counts(connection, 100, 200),
                             {"recorded_bans": 2, "repeat_records": 1})

    def test_service_isolated_from_web_and_logs(self):
        self.assertIn(b"RestrictAddressFamilies=AF_UNIX", ops.SERVICE)
        self.assertIn(b"CapabilityBoundingSet=\n", ops.SERVICE)
        self.assertIn(b"ReadWritePaths=/var/lib/tor-security-dashboard/fail2ban", ops.SERVICE)
        self.assertNotIn(b"/var/lib/tor-security-dashboard/public", ops.SERVICE)
        self.assertIn(b"OnCalendar=*-*-* *:00/15:00 UTC", ops.TIMER)
