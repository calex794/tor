"""Negative controls for all-screen coverage and checkout-bound receipts."""
import json
from pathlib import Path
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
from ui_shell_coverage import shell_coverage
from ui_viewport_coverage import manifest, read_rows


class ShellCoverageTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.log = Path(self.temp.name) / "tor-shell-audit.log"
        self.sha = "a" * 40
        self.run = "42"
        self.families = {r["screen_id"]: r["family"] for r in read_rows("shell-contract.tsv")}

    def write(self, records):
        self.log.write_text("".join("TOR_SHELL_AUDIT " + json.dumps(r) + "\n"
                                    for r in records), encoding="utf-8")

    def record(self, screen, width, issues=()):
        return {"screen": screen, "width": width, "family": self.families[screen],
                "sha": self.sha, "run": self.run, "issues": list(issues),
                "result": "fail" if issues else "pass", "geometry": {"shape": {}}}

    def check(self):
        return shell_coverage([self.log], self.sha, self.run)

    def test_all_registered_pairs_required_and_failure_not_overwritten(self):
        records = [self.record(row["screen_id"], width)
                   for row in manifest() for width in (1440, 390)]
        self.write(records)
        expected, passed, failed, missing, _, complete = self.check()
        self.assertEqual(expected, passed)
        self.assertFalse(failed or missing)
        self.assertEqual(complete, len(manifest()))
        removed = records.pop()
        self.write(records)
        self.assertEqual(self.check()[3], {(removed["screen"], removed["width"])})
        self.write(records + [removed, self.record("GET /library/shared", 390, ["library-shell"])])
        self.assertEqual(self.check()[2], {("GET /library/shared", 390)})

    def test_stale_foreign_unknown_and_malformed_receipts_refused(self):
        row = self.record("GET /me/library", 1440)
        for key, value in (("sha", "b"*40), ("run", "43"), ("family", "public"),
                           ("screen", "GET /unknown"), ("width", 320), ("issues", ["hidden"])):
            with self.subTest(key=key):
                self.write([{**row, key: value}])
                with self.assertRaises(ValueError):
                    self.check()

    def test_gate_is_wired_into_real_browser_jobs_and_preflight(self):
        workflow = (ROOT / ".github/workflows/tor-integration.yml").read_text(encoding="utf-8")
        self.assertIn("node --test tools/ui_shell_contract.test.cjs", workflow)
        self.assertIn("test_ui_shell_coverage.py", workflow)
        self.assertIn("pattern: tor-ui-shell-*", workflow)
        self.assertIn(' --sha "$GITHUB_SHA" --run "$GITHUB_RUN_ID"', workflow)
        for job in ("postgres-runtime", "pg-rec-browser", "pg-reading-analytics",
                    "reader-browser", "visual", "author-cover", "s3-cover-build", "paid-private-e2e"):
            block = workflow.split("\n  " + job + ":\n", 1)[1]
            import re
            block = re.split(r"\n  [a-z0-9-]+:\n", block, maxsplit=1)[0]
            self.assertIn("Retain redacted HTML shell audit receipts", block, job)
            self.assertIn("overwrite: true", block, job)


if __name__ == "__main__":
    unittest.main()
