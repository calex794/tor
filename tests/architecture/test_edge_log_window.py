"""Check the real JSON contract, including rejected requests and time windows."""
from datetime import datetime, timezone
import json
from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
from edge_log_window import parse_record, summarize_edge

NOW = datetime(2026, 12, 20, 12, 0, tzinfo=timezone.utc)


def line(**changes):
    obj = {"ts": "2026-12-20T16:59:30+05:00", "class": "allowed_other",
           "route": "reading", "method": "GET", "allowed": "1", "status": "200",
           "limit": "PASSED", "rt": "0.017", "urt": "0.015",
           "upstream_status": "200", "bytes": "250"}
    obj.update(changes)
    return json.dumps(obj)


class EdgeWindow(unittest.TestCase):
    def test_admission_is_distinct_from_upstream_status_and_bot_claim(self):
        denied = {"allowed": "0", "status": "404", "upstream_status": "-", "urt": "-", "limit": "-"}
        rows = [line(**{"class": kind, **denied}) for kind in ("scanner_candidate", "unmatched")]
        rows.extend([line(**{"class": "crawler_claimed"}, limit="REJECTED_DRY_RUN"),
                     line(status="429", limit="REJECTED", upstream_status="-", urt="-"),
                     line(status="503", upstream_status="503", rt="0.110")])
        result = summarize_edge(rows, now=NOW)
        self.assertEqual(result["requests"], 5)
        self.assertEqual(result["forwarded_denials"], 0)
        stats = result["classes"]
        self.assertEqual(stats["crawler_claimed"]["would_reject"], 1)
        self.assertEqual(stats["allowed_other"]["rejected"], 1)
        self.assertEqual(stats["allowed_other"]["http_5xx"], 1)
        self.assertEqual(stats["allowed_other"]["bytes"], 500)
        self.assertEqual(stats["allowed_other"]["request_time"]["p95_ms"], 110)
        self.assertEqual(stats["allowed_other"]["upstream_time"]["samples"], 1)
        self.assertIsNone(stats["unmatched"]["upstream_time"])
        self.assertEqual(stats["scanner_candidate"]["upstream"], 0)

    def test_denial_that_reached_upstream_is_critical(self):
        raw = line(**{"class": "unmatched"}, allowed="0")
        self.assertEqual(summarize_edge([raw], now=NOW)["forwarded_denials"], 1)

    def test_bad_rows_do_not_reveal_data_or_create_dimensions(self):
        rows = [line(**{key: val}) for key, val in (
            ("url", "/private-content"), ("class", "private-content"), ("route", "/books/42"),
            ("method", "trace"), ("bytes", "-1"), ("rt", "NaN"), ("urt", "Infinity"),
            ("limit", "private-content"), ("allowed", "0"), ("status", "999"),
            ("ts", "2026-12-20"), ("upstream_status", "200, 200"), ("bytes", True))]
        rows.extend(["{", "x" * 2048, '["private-content"]', '{"method": "GET",' + line()[1:]])
        for row in rows:
            self.assertIsNone(parse_record(row))
        report = summarize_edge(rows, now=NOW)
        self.assertEqual(report["invalid_lines"], len(rows))
        self.assertEqual(report["classes"], {})
        self.assertNotIn("private-content", json.dumps(report))

    def test_window_excludes_future_and_old_events(self):
        rows = [line(ts=stamp) for stamp in ("2026-12-20T12:00:01Z", "2026-12-20T11:44:59Z",
                                              "2026-12-20T11:45:00Z")]
        report = summarize_edge(rows, now=NOW)
        self.assertEqual((report["requests"], report["outside_window"]), (1, 2))
        self.assertEqual(report["invalid_lines"], 0)

    def test_no_samples_are_not_latency_zero(self):
        self.assertEqual(summarize_edge([], now=NOW)["classes"], {})
        with self.assertRaises(ValueError):
            summarize_edge([], now=NOW, minutes=0)


if __name__ == "__main__":
    unittest.main()
