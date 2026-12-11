"""Verify reconciliation never silently closes unreviewed inputs."""
import json
from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from fuzz_review_reconcile import current, reconcile  # noqa: E402


def row(handler="a", policy="session"):
    return {
        "method": "POST", "template": "/api/example", "source": "a.rs",
        "handler": handler, "policy": policy, "priority": "P0-review",
        "review": "pending",
    }


def inventory():
    return {
        "http_review_queue": [row(), row("b")],
        "rust_candidate_queue": [
            {"source": "a.rs", "signal": "http_extractor", "lines": [1], "review": "pending"},
            {"source": "b.rs", "signal": "serialization", "lines": [4], "review": "pending"},
        ],
    }


def boundary(binding):
    return {"id": "test", "http_bindings": [binding], "evidence": [{"path": "a.rs"}]}


class FuzzReviewReconcileTests(unittest.TestCase):
    def test_exact_binding_not_path_or_file(self):
        result = reconcile(inventory(), [boundary(row())])
        self.assertEqual(result["summary"]["http_by_trace"], {"mapped": 1, "pending": 1})
        self.assertIsNone(result["http_review_queue"][1]["boundary"])
        self.assertEqual(result["summary"]["lexical_by_trace"], {
            "file_associated": 1, "pending": 1,
        })
        self.assertTrue(all(item["review"] == "pending" for item in result["rust_candidate_queue"]))
        self.assertEqual(result["summary"]["coverage_claims"], 0)

    def test_stale_policy_identity_and_duplicate_fail(self):
        for boundaries in [
            [boundary(row("unknown"))],
            [boundary(row(policy="public"))],
            [boundary(row()), boundary(row())],
        ]:
            with self.subTest(boundaries=boundaries), self.assertRaises(ValueError):
                reconcile(inventory(), boundaries)

    def test_actual_inventory_every_row_preserved(self):
        result = current(ROOT)
        summary = result["summary"]
        self.assertEqual(sum(summary["http_by_trace"].values()), summary["http_total"])
        self.assertEqual(sum(summary["lexical_by_trace"].values()), summary["lexical_total"])
        self.assertEqual(sum(summary["http_pending_by_priority"].values()),
                         summary["http_by_trace"].get("pending", 0))
        self.assertGreater(summary["http_by_trace"].get("mapped", 0), 0)
        self.assertEqual(summary["lexical_individually_reviewed"], 0)
        self.assertEqual(summary["coverage_claims"], 0)
        print("FUZZ-04B3_RECONCILIATION " + json.dumps(summary, sort_keys=True))


if __name__ == "__main__":
    unittest.main()
