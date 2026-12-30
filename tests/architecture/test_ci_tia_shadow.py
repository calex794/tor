"""Shadow RTS plans and comparisons are diagnostics, never acceptance."""
import json
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from ci_test_map import SUITES, SUITE_JOB_IDS, suite_api_job_names
from ci_tia_shadow import compact, compare, exact_paths, make_plan, POLICY


class ShadowTests(unittest.TestCase):
    def setUp(self):
        self.env = {"GITHUB_EVENT_NAME": "pull_request", "GITHUB_HEAD_REF": "fix/leaf",
                    "GITHUB_SHA": "a" * 40, "GITHUB_RUN_ID": "123", "GITHUB_RUN_ATTEMPT": "1"}
        self.event = {"pull_request": {"draft": False, "base": {"sha": "b" * 40},
                                       "head": {"sha": "c" * 40}}}

    def plan(self, paths):
        with patch("ci_tia_shadow.exact_paths", return_value=paths):
            return make_plan(ROOT, self.env, self.event)

    def needs(self):
        result = {job: {"result": "success"} for job in SUITE_JOB_IDS.values()}
        result["select"] = {"result": "success",
                            "outputs": {"suites": json.dumps(dict.fromkeys(SUITES, True))}}
        result["preflight"] = {"result": "success", "outputs": {"mode": "full"}}
        return result

    def observe(self, binding, needs):
        return compare(compact(binding), needs, self.env, self.event)

    def test_existing_selector_and_job_inventory(self):
        report = self.plan(["tools/visual-smoke.cjs"])
        self.assertEqual(report["status"], "planned")
        self.assertEqual({s for s, enabled in report["suites"].items() if enabled}, {"visual"})
        all_jobs = {job for names in suite_api_job_names().values() for job in names}
        self.assertEqual(set(report["selected_jobs"]) | set(report["omitted_jobs"]), all_jobs)
        self.assertFalse(set(report["selected_jobs"]) & set(report["omitted_jobs"]))
        self.assertEqual(report["selected_jobs"], ["visual"])
        self.assertEqual(len(all_jobs), 22)
        self.assertEqual(self.observe(report, self.needs())["status"], "clean_observation")

    def test_shared_contract_unknown_and_critical_remain_full(self):
        for path in ("Cargo.lock", "crates/contracts/src/paid_delivery.rs",
                     "crates/books/src/repositories/translation_team_books.rs",
                     "crates/web/src/auth.rs", "unknown.file"):
            with self.subTest(path=path):
                report = self.plan([path])
                self.assertTrue(all(report["suites"].values()))
                self.assertEqual(report["omitted_jobs"], [])
                self.assertEqual(self.observe(report, self.needs())["status"], "no_reduction")

    def test_possible_miss_is_not_hidden_by_selected_failure(self):
        report = self.plan(["tools/visual-smoke.cjs"])
        needs = self.needs()
        needs["crypto"]["result"] = "failure"
        needs["visual"]["result"] = "failure"
        result = self.observe(report, needs)
        self.assertEqual(result["status"], "possible_miss")
        self.assertEqual(result["possible_miss_suites"], ["crypto"])
        needs["crypto"]["result"] = "success"
        self.assertEqual(self.observe(report, needs)["status"], "selected_failure")

    def test_cancelled_and_skipped_are_inconclusive(self):
        report = self.plan(["tools/visual-smoke.cjs"])
        for outcome in ("cancelled", "skipped"):
            needs = self.needs()
            needs["crypto"]["result"] = outcome
            result = self.observe(report, needs)
            self.assertEqual(result["status"], "incomplete")
            self.assertFalse(result["all_suite_outcomes_observed"])

    def test_partial_actual_preflight_failure_and_missing_suite_rejected(self):
        report = self.plan(["tools/visual-smoke.cjs"])
        for case in ("partial", "preflight", "missing", "selector"):
            needs = self.needs()
            if case == "partial":
                needs["select"]["outputs"]["suites"] = json.dumps(report["suites"])
            elif case == "preflight":
                needs["preflight"]["result"] = "failure"
            elif case == "missing":
                del needs["crypto"]
            else:
                needs["select"]["result"] = "failure"
            self.assertEqual(self.observe(report, needs)["status"], "unavailable")

    def test_stale_attempt_or_sha_cannot_be_compared(self):
        for key, value in (("attempt", "2"), ("source_sha", "d" * 40),
                           ("head_sha", "e" * 40), ("policy", "other")):
            report = self.plan(["tools/visual-smoke.cjs"])
            report[key] = value
            self.assertEqual(self.observe(report, self.needs())["status"], "unavailable")

    def test_main_manual_draft_and_explicit_test_profiles_not_samples(self):
        for env, event in (
            ({**self.env, "GITHUB_EVENT_NAME": "push"}, self.event),
            ({**self.env, "GITHUB_EVENT_NAME": "workflow_dispatch"}, self.event),
            ({**self.env, "GITHUB_HEAD_REF": "test/coverage"}, self.event),
            ({**self.env, "GITHUB_HEAD_REF": "fix/100k-acceptance"}, self.event),
            (self.env, {"pull_request": {**self.event["pull_request"], "draft": True}}),
        ):
            self.assertEqual(make_plan(ROOT, env, event)["status"], "not_eligible")

    def test_exact_merge_and_rename_paths(self):
        binding = compact(self.plan(["tools/visual-smoke.cjs"]))
        with patch("ci_tia_shadow.git", side_effect=[
            b"a" * 40 + b"\n", b"b" * 40 + b" " + b"c" * 40 + b"\n",
            b"crates/books/old.rs\0crates/storage/new.rs\0",
        ]) as git:
            self.assertEqual(exact_paths(ROOT, binding),
                             ["crates/books/old.rs", "crates/storage/new.rs"])
            self.assertIn("--no-renames", git.call_args_list[-1].args)
        with patch("ci_tia_shadow.git", side_effect=[b"a" * 40, b"c" * 40 + b" " + b"b" * 40]):
            with self.assertRaises(ValueError):
                exact_paths(ROOT, binding)

    def test_unavailable_diff_is_not_a_pass(self):
        with patch("ci_tia_shadow.exact_paths", side_effect=ValueError("bad parents")):
            self.assertEqual(make_plan(ROOT, self.env, self.event)["status"], "unavailable")

    def test_workflow_diagnostics_never_feed_gate(self):
        select = (ROOT / ".github/workflows/ci-selection.yml").read_text()
        integration = (ROOT / ".github/workflows/tor-integration.yml").read_text()
        self.assertIn("suites: ${{ steps.plan.outputs.suites }}", select)
        self.assertIn("tia_shadow: ${{ steps.tia-shadow.outputs.binding }}", select)
        required = integration.split("\n  ci-required:\n", 1)[1]
        self.assertNotIn("tia_shadow", integration.split("\n  ci-required:\n", 1)[0])
        self.assertLess(required.index("run: python3 tools/verify_ci_gate.py"),
                        required.index("python3 tools/ci_tia_shadow.py compare"))
        self.assertIn("if: always() && !cancelled() && github.event_name == 'pull_request'", required)
        self.assertIn("continue-on-error: true", required.split("name: TIA shadow comparison", 1)[1])


if __name__ == "__main__":
    unittest.main()
