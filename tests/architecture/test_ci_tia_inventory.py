"""TIA-02A: exact job identity, libtest reconciliation and negative controls."""
from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from ci_tia_inventory import expected_jobs, inventory, parse_log


SHA = "a" * 40
MERGE = "b" * 40
HEADER = "     Running tests/slices_pg.rs (target/debug/build/tor-books/abcdef/out/slices_pg-abcdef)"
CHECKOUT = "[command]/usr/bin/git log -1 --format=%H\n" + MERGE + "\n"
SINGLE = HEADER + """
running 2 tests
test s028_assign_team ... ok
test denied_owner - should panic ... ok
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 1 filtered out; finished in 0.01s
"""
IGNORED = HEADER + """
running 1 test
test s028_assign_team ... ignored, requires PG
test result: ok. 0 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.00s
"""


class ParserTests(unittest.TestCase):
    def test_exact_named_rows_timestamp_color_and_should_panic(self):
        log = CHECKOUT + "\n".join(
            "2026-12-30T20:55:09.123Z \x1b[32m" + line + "\x1b[0m"
            for line in SINGLE.splitlines())
        result = parse_log(log)
        self.assertEqual(result["checkout_sha_observations"], [MERGE])
        self.assertEqual(result["raw_summary_totals"]["passed"], 2)
        block = result["blocks"][0]
        self.assertEqual(block["status"], "reconciled")
        self.assertEqual(block["cases"][0]["logical_key"],
                         ["tor-books", "tests/slices_pg.rs", "s028_assign_team"])
        self.assertEqual(block["cases"][0]["scenario_name_hints"], ["S028"])
        self.assertTrue(block["cases"][1]["should_panic"])

    def test_nested_child_process_does_not_assign_outer_counts(self):
        log = HEADER + """
running 2 tests
test probe ... ok
running 1 test
test probe ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
test parent ... ok
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
"""
        result = parse_log(log)
        self.assertEqual(result["raw_summary_totals"]["passed"], 3)
        self.assertEqual(result["raw_summary_count"], 2)
        self.assertEqual(result["blocks"][0]["status"], "unresolved")
        self.assertNotIn("cases", result["blocks"][0])

    def test_nonstandard_output_missing_and_duplicate_names_are_unresolved(self):
        for log in (SINGLE.replace("... ok", "... printed diagnostic", 1),
                    SINGLE.replace("denied_owner", "s028_assign_team"),
                    SINGLE.split("test result:", 1)[0], HEADER):
            with self.subTest(log=log):
                self.assertEqual(parse_log(log)["blocks"][0]["status"], "unresolved")

    def test_unknown_package_and_unattributed_summaries_are_not_ids(self):
        for log in (SINGLE.replace("tor-books", "tor-unknown"),
                    SINGLE.replace(HEADER, ""),
                    SINGLE.replace("tests/slices_pg.rs", "../slices_pg.rs")):
            with self.subTest(log=log):
                self.assertEqual(parse_log(log)["blocks"][0]["status"], "unresolved")

    def test_same_test_separate_invocations_and_failed_outcome(self):
        failed = SINGLE.replace("denied_owner - should panic ... ok",
                                "denied_owner - should panic ... FAILED")
        failed = failed.replace("ok. 2 passed; 0 failed", "FAILED. 1 passed; 1 failed")
        parsed = parse_log(SINGLE + IGNORED + failed)
        self.assertEqual([b["status"] for b in parsed["blocks"]], ["reconciled"] * 3)
        self.assertEqual(parsed["raw_summary_totals"]["failed"], 1)
        self.assertEqual(parsed["raw_summary_totals"]["ignored"], 1)
        self.assertEqual(parsed["blocks"][2]["cases"][1]["outcome"], "failed")

    def test_distinct_crates_do_not_collapse_same_test_target_name(self):
        rows = parse_log(SINGLE + SINGLE.replace("tor-books", "tor-accounts"))["blocks"]
        self.assertNotEqual(rows[0]["cases"][0]["logical_key"],
                            rows[1]["cases"][0]["logical_key"])


class InventoryTests(unittest.TestCase):
    def setUp(self):
        self.run = {"name": "TOR integration CI", "id": 123, "run_attempt": 2,
                    "head_sha": SHA, "event": "pull_request",
                    "status": "completed", "conclusion": "success"}
        self.jobs = {"jobs": [
            {"id": i, "run_id": 123, "run_attempt": 2, "head_sha": SHA,
             "name": name, "status": "completed", "conclusion": "success"}
            for i, name in enumerate(sorted(expected_jobs()), 1)
        ]}
        self.jobs["total_count"] = len(self.jobs["jobs"])

    def test_full_job_inventory_repeated_keys_and_checkout(self):
        def read(job):
            return CHECKOUT + (SINGLE if job == 1 else IGNORED if job == 2 else "")
        result = inventory(self.run, self.jobs, read)
        summary = result["summary"]
        self.assertEqual(summary["expected_jobs"], 25)
        self.assertTrue(summary["complete_job_listing_and_logs"])
        self.assertTrue(summary["checkout_identity_consistent"])
        self.assertEqual(summary["checkout_sha_observations"], [MERGE])
        self.assertEqual(summary["observed_logical_test_keys"], 2)
        self.assertEqual(summary["keys_observed_passed"], 2)
        self.assertEqual(summary["keys_observed_ignored_without_named_pass"], 0)

    def test_wrong_attempt_head_and_incomplete_api_page_rejected(self):
        for key, value in (("run_attempt", 1), ("run_id", 124), ("head_sha", MERGE)):
            with self.subTest(key=key):
                original = self.jobs["jobs"][0][key]
                self.jobs["jobs"][0][key] = value
                with self.assertRaises(ValueError):
                    inventory(self.run, self.jobs, lambda _: CHECKOUT)
                self.jobs["jobs"][0][key] = original
        self.jobs["total_count"] += 1
        with self.assertRaises(ValueError):
            inventory(self.run, self.jobs, lambda _: CHECKOUT)

    def test_missing_log_and_missing_expected_job_are_explicit(self):
        missing = self.jobs["jobs"].pop()
        self.jobs["total_count"] -= 1
        summary = inventory(self.run, self.jobs, lambda i: None if i == 1 else CHECKOUT)["summary"]
        self.assertEqual(summary["missing_jobs"], [missing["name"]])
        self.assertFalse(summary["complete_job_listing_and_logs"])
        self.assertFalse(summary["checkout_identity_consistent"])

    def test_inconsistent_checkout_or_main_sha_never_consistent(self):
        summary = inventory(self.run, self.jobs, lambda i: CHECKOUT.replace(
            MERGE, SHA) if i == 1 else CHECKOUT)["summary"]
        self.assertFalse(summary["checkout_identity_consistent"])
        self.run["event"] = "push"
        summary = inventory(self.run, self.jobs, lambda _: CHECKOUT)["summary"]
        self.assertFalse(summary["checkout_identity_consistent"])


if __name__ == "__main__":
    unittest.main()
