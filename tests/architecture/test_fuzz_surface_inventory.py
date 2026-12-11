"""FUZZ-04A: inventory must preserve separate handlers and expose gaps."""
from pathlib import Path
import json
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from fuzz_surface_inventory import (  # noqa: E402
    build_inventory, lexical_candidates, route_rows,
)


def binding(method="GET", handler="demo", policy="public"):
    return {
        "method": method, "template": "/api/v1/books/{id}",
        "source": "crates/web/src/lib.rs", "handler": handler, "policy": policy,
    }


class FuzzSurfaceInventoryTests(unittest.TestCase):
    def test_distinct_handlers_are_not_collapsed(self):
        rows = [binding(), binding(handler="pg", policy="scoped")]
        self.assertEqual(len(route_rows(rows, list(reversed(rows)))), 2)
        self.assertEqual(route_rows(rows, rows)[1]["priority"], "P0-review")

    def test_drift_duplicates_and_unknown_policy_fail_closed(self):
        valid = [binding()]
        for actual in [[], [binding(handler="other")], valid * 2]:
            with self.subTest(actual=actual), self.assertRaises(ValueError):
                route_rows(valid, actual)
        with self.assertRaises(ValueError):
            route_rows([binding(policy="invented")], valid)

    def test_write_and_nonpublic_routes_get_review_priority(self):
        for row in [binding("POST"), binding(policy="session"), binding(handler="paid_grant")]:
            with self.subTest(row=row):
                self.assertEqual(route_rows([row], [row])[0]["priority"], "P0-review")

    def test_candidate_signals_are_locations_not_content(self):
        source = "crates/books/src/services/import.rs"
        text = "// ZipArchive\nZipArchive::new(x);\nserde_json::from_slice(x);\n#[cfg(test)]\nFile::open(x);"
        candidates = lexical_candidates(source, text)
        self.assertEqual(candidates, [
            {"source": source, "signal": "archive_or_compression", "lines": [2], "review": "pending"},
            {"source": source, "signal": "serialization", "lines": [3], "review": "pending"},
        ])
        self.assertEqual(lexical_candidates("crates/x/src/tests.rs", text), [])

    def test_current_repository_is_accounted_for(self):
        result = build_inventory(ROOT)
        summary = result["summary"]
        self.assertGreater(summary["http_bindings"], 0)
        self.assertGreater(summary["candidate_files"], 0)
        self.assertEqual(summary["http_bindings"], len(result["http_review_queue"]))
        self.assertEqual(summary["http_bindings"], sum(summary["http_by_policy"].values()))
        self.assertLessEqual(summary["http_paths"], summary["http_operations"])
        self.assertLessEqual(summary["http_operations"], summary["http_bindings"])
        self.assertEqual(summary["candidate_signal_groups"], len(result["rust_candidate_queue"]))
        print("FUZZ-04A_SUMMARY " + json.dumps(summary, sort_keys=True))


if __name__ == "__main__":
    unittest.main()
