"""GLOBAL-06: reject mixed checkout evidence and preserve independent metrics."""
import hashlib
from pathlib import Path
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from global_coverage_join import build_report, ORDINARY, RUNTIME  # noqa: E402
from global_coverage_other import browser_union, sql_evidence  # noqa: E402
from global_coverage_report import make_evidence  # noqa: E402


class GlobalCoverageJoinTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.rust = "crates/a/src/lib.rs"
        self.missing = "crates/a/src/missing.rs"
        self.js = "crates/web/assets/demo.js"
        self.unseen = "crates/web/assets/unseen.js"
        self.migration = "migrations/202601010001_first.sql"
        self.script = "tools/demo.py"
        self.inv = {"source_sha": "a" * 40, "files": [
            self.row(self.rust, "rust_src", crate="a"),
            self.row(self.missing, "rust_src", crate="a"),
            self.row(self.js, "browser_or_template", crate="web"),
            self.row(self.unseen, "browser_or_template", crate="web"),
            self.row(self.migration, "sql_migration"),
            self.row(self.script, "tooling"),
        ]}
        self.text = "a😀bc"
        for path in (self.js, self.unseen):
            file = self.root / path
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_text(self.text, encoding="utf-8")
        self.tests = [self.rust_report(name, [1, 2], [1]) for name in ORDINARY + RUNTIME]
        self.fuzz = [self.rust_report("fuzz:demo", [2, 3], [2, 3])]

    def row(self, path, category, crate=None):
        return {"path": path, "category": category, "crate": crate, "mode": "100644",
                "blob": hashlib.sha1(path.encode(), usedforsecurity=False).hexdigest(),
                "source_kind": "mixed_or_production_review"}

    def rust_report(self, profile, executable, covered):
        return make_evidence(self.inv, profile, {self.rust: {
            "executable": executable, "covered": covered,
        }}, {self.rust: {"functions": {"count": 2, "covered": 1}}})

    def browser(self, ranges):
        digest = hashlib.sha256(self.text.encode()).hexdigest()
        count = sum(b - a for a, b in ranges)
        return {"schema": "tor_browser_coverage_report_v1", "source_sha": self.inv["source_sha"],
                "assets": 2, "observed_assets": 1, "unobserved_assets": 1,
                "covered_utf16_units": count, "observed_source_utf16_units": 5,
                "files": [
                    {"path": self.js, "sha256": digest, "units": 5,
                     "covered": count, "status": "observed_exact_source", "ranges": ranges},
                    {"path": self.unseen, "sha256": digest, "units": 5,
                     "covered": None, "status": "not_observed", "ranges": []},
                ]}

    def sql(self):
        rows = {r["path"]: r for r in self.inv["files"]}
        files = []
        for path, state in ((self.migration, "applied_both_lanes"), (self.script, "syntax_checked")):
            row = {k: rows[path][k] for k in ("path", "blob", "category")}
            row["status"] = state
            if path == self.migration:
                row.update(fresh=True, upgrade=True)
            else:
                row["checker"] = "python_ast"
            files.append(row)
        return {"schema": "tor_global_sql_infra_v1", "source_sha": self.inv["source_sha"],
                "summary": {"scoped_paths": 2, "tracked_migrations": 1, "fresh_applied": 1,
                            "upgrade_applied": 1, "file_states": {
                                "applied_both_lanes": 1, "syntax_checked": 1}},
                "files": files, "limitations": ["application is not SQL coverage"]}

    def join(self, tests=None, fuzz=None, browsers=None, sql=None, partial=False):
        return build_report(self.inv, self.tests if tests is None else tests,
                            self.fuzz if fuzz is None else fuzz, ["demo"],
                            browsers if browsers is not None else {
                                "visual": self.browser([[0, 3]]),
                                "reader-browser": self.browser([[2, 5]]),
                            },
                            self.sql() if sql is None else sql, self.root, partial)

    def test_exact_union_and_increment(self):
        report = self.join()
        self.assertTrue(report["evidence_complete"])
        rust = report["rust"]
        self.assertEqual(rust["all_tests"]["totals"]["mapped_line_coverage"]["covered"], 1)
        self.assertEqual(rust["combined"]["totals"]["mapped_line_coverage"]["count"], 3)
        self.assertEqual(rust["combined"]["totals"]["mapped_line_coverage"]["covered"], 3)
        self.assertEqual(rust["fuzz_increment"]["totals"], {
            "additional_executable_lines": 1, "additional_executed_lines": 2,
            "additional_hits_on_test_mapped_lines": 1,
        })
        self.assertEqual(rust["gaps"]["unmapped_files"], [self.missing])
        self.assertEqual(rust["per_profile_llvm_metrics"]["tests:default"]["functions"]["total"]["count"], 2)
        self.assertEqual(report["browser"]["observed_utf16_coverage"]["covered"], 5)
        self.assertEqual(report["browser"]["unobserved_assets"], 1)
        self.assertEqual(report["sql_infra"]["summary"]["fresh_applied"], 1)

    def test_missing_profiles_require_explicit_partial(self):
        with self.assertRaises(ValueError):
            self.join(tests=self.tests[:1], fuzz=[], browsers={})
        report = build_report(self.inv, self.tests[:1], [], ["demo"], {}, None, self.root, True)
        self.assertFalse(report["evidence_complete"])
        self.assertEqual(len(ORDINARY + RUNTIME), 13)
        self.assertEqual(len(report["missing_profiles"]["tests"]), 12)
        self.assertEqual(report["missing_profiles"]["fuzz"], ["fuzz:demo"])
        self.assertIsNone(report["rust"]["combined"])
        self.assertIsNone(report["browser"])
        self.assertIsNone(report["sql_infra"])

    def test_invalid_profiles_even_in_partial_mode(self):
        for tests in (self.tests + [self.tests[0]], self.tests + [
                self.rust_report("tests:unknown", [1], [1])]):
            with self.assertRaises(ValueError):
                self.join(tests=tests, partial=True)
        with self.assertRaises(ValueError):
            self.join(fuzz=[self.rust_report("fuzz:unknown", [1], [1])], partial=True)

    def test_reject_stale_or_invalid_rust_evidence(self):
        wrong = {**self.tests[0], "source_sha": "b" * 40}
        with self.assertRaises(ValueError):
            self.join(tests=[wrong, *self.tests[1:]], partial=True)
        bad = self.rust_report("tests:default", [1], [2])
        with self.assertRaises(ValueError):
            self.join(tests=[bad, *self.tests[1:]], partial=True)

    def test_browser_rejects_stale_digest_and_fabricated_totals(self):
        for change in ("sha", "digest", "summary", "duplicate", "range"):
            evidence = self.browser([[0, 3]])
            if change == "sha":
                evidence["source_sha"] = "b" * 40
            elif change == "digest":
                evidence["files"][0]["sha256"] = "b" * 64
            elif change == "summary":
                evidence["covered_utf16_units"] = 5
            elif change == "duplicate":
                evidence["files"][1] = evidence["files"][0]
            else:
                evidence["files"][0]["ranges"] = [[0, 6]]
            with self.subTest(change=change), self.assertRaises(ValueError):
                browser_union(self.inv, {"visual": evidence}, self.root)

    def test_sql_rejects_missing_lane_foreign_blob_and_unmeasured_migration(self):
        for change in ("lane", "blob", "status", "summary", "sha"):
            report = self.sql()
            if change == "lane":
                report["files"][0]["upgrade"] = False
            elif change == "blob":
                report["files"][0]["blob"] = "b" * 40
            elif change == "status":
                report["files"][0]["status"] = "not_measured"
            elif change == "sha":
                report["source_sha"] = "b" * 40
            else:
                report["summary"]["fresh_applied"] = 2
            with self.subTest(change=change), self.assertRaises(ValueError):
                sql_evidence(self.inv, report)

    def test_join_triggers_existing_fuzzer_on_pr_without_expanding_push(self):
        workflow = (ROOT / ".github/workflows/tor-rust-fuzz.yml").read_text()
        pr, push = workflow.split("  push:", 1)
        for path in ("tools/global_coverage_join.py", "tools/global_coverage_other.py",
                     "tests/architecture/test_global_coverage_join.py"):
            self.assertIn(path, pr)
            self.assertNotIn(path, push)
        self.assertIn("needs: fuzz", workflow)
        self.assertNotIn("continue-on-error", workflow)


if __name__ == "__main__":
    unittest.main()
