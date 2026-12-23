"""Regression cases for minute windows, bounded memory and honest coverage."""
from datetime import datetime, timedelta, timezone
import gzip
from io import BytesIO
from itertools import chain, repeat
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
from edge_log_window import Latency, MAX_LINE, summarize_edge
from security_log_report import MAX_SOURCES, log_lines, parse_line, summarize

NOW = datetime(2026, 12, 21, 12, 0, tzinfo=timezone.utc)


def event(seconds=1, ip="192.0.2.42", status=429):
    stamp = (NOW - timedelta(seconds=seconds)).isoformat()
    return f"ts={stamp} ip={ip} method=GET status={status} route=reading limiter=- rt=0.010\n"


def edge(**overrides):
    data = dict(ts="2026-12-21T16:59:59+05:00", route="reading", method="GET",
                allowed="1", status="200", limit="PASSED", rt="0.007", urt="0.006",
                upstream_status="200", bytes="250")
    data["class"] = "allowed_other"
    return json.dumps({**data, **overrides})


class StreamTests(unittest.TestCase):
    def test_early_incident_survives_more_than_one_hundred_thousand_later_lines(self):
        rows = chain([event(910), event(900, status=503)], repeat(event(status=200), 100_001))
        out = summarize(rows, now=NOW)
        self.assertEqual(out["requests"], 100_002)
        self.assertEqual(out["coverage"]["examined_lines"], 100_003)
        self.assertTrue(out["coverage"]["observed_before_start"])
        self.assertEqual(out["per_minute"][0]["http_5xx"], 1)
        self.assertEqual(len(out["coverage"]["empty_full_minutes_utc"]), 13)
        self.assertEqual(sum(m["requests"] for m in out["per_minute"]), out["requests"])

    def test_edge_preserves_first_forwarded_denial_and_utc_boundaries(self):
        denial = edge(**{"class": "unmatched", "allowed": "0", "status": "404"})
        rows = chain([denial], repeat(edge(), 100_001))
        out = summarize_edge(rows, now=NOW)
        self.assertEqual(out["requests"], 100_002)
        self.assertEqual(out["forwarded_denials"], 1)
        self.assertEqual(out["per_minute"][0]["minute_utc"], "2026-12-21T11:59:00+00:00")
        self.assertEqual(out["per_minute"][0]["forwarded_denials"], 1)
        self.assertEqual(out["classes"]["allowed_other"]["request_time"]["p95_ms"], 7)

    def test_invalid_or_torn_records_never_inject_a_second_event(self):
        raw = (b"x" * (MAX_LINE + 1) + event().encode() + event().encode()
               + event().rstrip().encode())
        out = summarize(log_lines(BytesIO(raw)), now=NOW)
        self.assertEqual((out["invalid_lines"], out["requests"]), (2, 1))
        self.assertIsNone(parse_line(event(ip="fe80::1%private")))
        self.assertNotIn("192.0.2.42", json.dumps(out))
        self.assertFalse(out["coverage"]["observed_before_start"])

    def test_high_cardinality_is_reported_without_losing_global_counts(self):
        rows = (event(ip=f"10.{n // 256}.{n % 256}.9") for n in range(MAX_SOURCES + 3))
        out = summarize(rows, now=NOW)
        self.assertFalse(out["candidate_ranking_complete"])
        self.assertEqual(out["untracked_source_signals"], 3)
        self.assertEqual(out["requests"], MAX_SOURCES + 3)
        self.assertEqual(out["per_minute"][0]["signals"], MAX_SOURCES + 3)
        hist = Latency()
        for ms in range(Latency.MAX_VALUES + 1):
            hist.add(ms)
        self.assertIsNone(hist.report()["p95_ms"])
        self.assertEqual(hist.report()["max_ms"], Latency.MAX_VALUES)

    def test_rotation_and_nonzero_exit_for_partial_input(self):
        with tempfile.TemporaryDirectory() as tmp:
            current, old = Path(tmp) / "security", Path(tmp) / "security.1.gz"
            now = datetime.now(timezone.utc) - timedelta(seconds=1)
            line = event().replace((NOW - timedelta(seconds=1)).isoformat(), now.isoformat())
            current.write_text(line + "malformed-secret\n")
            with gzip.open(old, "wt") as stream:
                stream.write(line)
            cmd = [sys.executable, str(ROOT / "tools/security_log_report.py"),
                   "--file", str(current), "--previous", str(old)]
            result = subprocess.run(cmd, capture_output=True, text=True, timeout=5)
            self.assertEqual(result.returncode, 1)
            report = json.loads(result.stdout)
            self.assertEqual(report["coverage"]["input_files"], 2)
            self.assertEqual((report["requests"], report["invalid_lines"]), (2, 1))
            self.assertNotIn("malformed-secret", result.stdout + result.stderr)
            denied = subprocess.run(cmd[:-1] + [str(current)], capture_output=True, timeout=5)
            self.assertEqual(denied.returncode, 2)


if __name__ == "__main__":
    unittest.main()
