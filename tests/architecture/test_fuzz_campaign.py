"""Long-campaign planning, failure classification and isolation controls."""
from datetime import date, timedelta
from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "fuzz/tools"))

from campaign import make_plan, parse_log, SHARDS, targets


class FuzzCampaignTests(unittest.TestCase):
    def plan(self, names, day="2026-12-28", profile="daily", run_id="123", attempt="1"):
        return make_plan(names, profile, day, "a" * 40, run_id, attempt, "b" * 64)

    def test_exact_weekly_rotation_and_budget(self):
        for count in (14, 19, len(targets())):
            names = [f"target_{i:02}" for i in range(count)]
            deep = []
            for offset in range(7):
                day = (date(2026, 12, 28) + timedelta(days=offset)).isoformat()
                p = self.plan(names, day)
                rows = [r for lane in p["lanes"] for r in lane]
                self.assertEqual(len(p["lanes"]), SHARDS)
                self.assertEqual(sorted(r["target"] for r in rows), names)
                self.assertTrue(all(r["runs"] == -1 for r in rows))
                self.assertTrue(all(r["seconds"] in (900, 3600) for r in rows))
                self.assertLessEqual(max(p["lane_seconds"]), 160 * 60)
                deep.extend(r["target"] for r in rows if r["seconds"] == 3600)
                if count == 14:
                    self.assertEqual(p["planned_seconds"], 18000)
            self.assertEqual(sorted(deep), names)

    def test_pilot_short_and_reproducible_seeds(self):
        names = targets()
        first = self.plan(names, profile="pilot")
        self.assertEqual(first, self.plan(list(reversed(names)), profile="pilot"))
        self.assertEqual(first["planned_seconds"], len(names) * 30)
        rows = [r for lane in first["lanes"] for r in lane]
        self.assertTrue(all(r["seconds"] == 30 and r["runs"] == 10000 for r in rows))
        self.assertTrue(all(0 < r["seed"] < 2**32 for r in rows))
        self.assertNotEqual(first, self.plan(names, profile="pilot", run_id="124"))
        self.assertNotEqual(first, self.plan(names, profile="pilot", attempt="2"))

    def test_log_success_only_with_exact_completion(self):
        log = "#100 DONE cov: 20 ft: 31 corp: 5/10b\nDone 100 runs in 3 second(s)\n"
        self.assertEqual(parse_log(log, 0, None), {
            "status": "completed", "iterations": 100, "engine_seconds": 3,
            "coverage_edges": 20, "features": 31})
        self.assertEqual(parse_log(log + log, 0, None)["status"], "incomplete")
        self.assertEqual(parse_log("", 0, None)["status"], "incomplete")
        self.assertEqual(parse_log("ERROR: AddressSanitizer: fixture", 1, None)["status"],
                         "candidate_failure")
        self.assertEqual(parse_log(log, 1, None)["status"], "execution_error")
        self.assertEqual(parse_log(log, 0, "resource_budget")["status"], "resource_budget")

    def test_bad_plan_identity(self):
        for names in (["x"] * 4, ["a", "b", "c"], ["a", "b", "c", "../d"]):
            with self.assertRaises(ValueError):
                self.plan(names)
        with self.assertRaises(ValueError):
            self.plan(targets(), run_id="not-a-run")

    def test_workflow_separate_and_public_safe(self):
        workflow = (ROOT / ".github/workflows/tor-fuzz-campaign.yml").read_text()
        smoke = (ROOT / ".github/workflows/tor-rust-fuzz.yml").read_text()
        for marker in ("  schedule:", "43 0 * * *", "shard: [0, 1, 2, 3]",
                       "fail-fast: false", "contents: read", "persist-credentials: false",
                       "actions/cache/restore@v4", "actions/cache/save@v4",
                       "tor-fuzz-long-v1-", "fuzz/tools/corpus_state.py snapshot",
                       "needs: [plan, campaign]", "retention-days: 90"):
            self.assertIn(marker, workflow)
        for marker in ("  push:", "secrets.", "contents: write", "pull_request_target:",
                       "environment:", "continue-on-error:", "path: \${{ runner.temp }}/campaign-raw"):
            self.assertNotIn(marker.replace("\\$", "$"), workflow)
        self.assertNotIn("tor-fuzz-long-v1-", smoke)
        self.assertIn("-runs=10000", smoke)
        self.assertIn("-max_total_time=30", smoke)
        save = workflow.split("- name: Save separate verified long corpus", 1)[1]
        self.assertIn("github.ref == 'refs/heads/main'", save)
        self.assertIn("inputs.profile == 'daily'", save)
        self.assertLess(workflow.index("corpus_state.py snapshot"), workflow.index("actions/cache/save@v4"))
