"""Global coverage must preserve missing files and deduplicate line identities."""
from pathlib import Path
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from global_coverage_inventory import classify, inventory, named_test  # noqa: E402
from global_coverage_report import combine, line_rows, make_evidence, parse_lcov, llvm_summary  # noqa: E402


class GlobalCoverageTests(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.root = Path(work.name)
        self.paths = ["crates/a/src/lib.rs", "crates/a/src/missing.rs", "crates/b/src/lib.rs"]
        for path in self.paths:
            file = self.root / path
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_text("fn example() {}")
        self.inv = {
            "source_sha": "a" * 40,
            "files": [
                {"path": path, "blob": str(i) * 40, "category": "rust_src",
                 "crate": path.split("/")[1], "source_kind": "mixed_or_production_review"}
                for i, path in enumerate(self.paths)
            ],
        }

    def test_inventory_preserves_actual_workspace(self):
        result = inventory(ROOT)
        summary = result["summary"]
        self.assertEqual(len(result["files"]), summary["tracked_paths"])
        self.assertEqual(len({r["path"] for r in result["files"]}), summary["tracked_paths"])
        self.assertEqual(sum(summary["by_category"].values()), summary["tracked_paths"])
        self.assertEqual(len(summary["rust_source_by_crate"]), summary["workspace_crates"])
        self.assertGreater(summary["workspace_crates"], 0)
        self.assertEqual(sum(summary["rust_source_by_crate"].values()), summary["by_category"]["rust_src"])
        self.assertGreater(summary["by_category"]["sql_migration"], 0)

    def test_classification_not_exclusion(self):
        self.assertEqual(classify("crates/a/src/tests.rs"), "rust_src")
        self.assertTrue(named_test("crates/a/src/tests.rs"))
        self.assertEqual(classify("crates/a/tests/pg.rs"), "crate_test")
        self.assertEqual(classify("crates/web/assets/a.js"), "browser_or_template")
        self.assertEqual(classify("migrations/a.sql"), "sql_migration")
        self.assertEqual(classify("ops/backup.sh"), "operator")

    def test_lcov_filters_exact_paths_and_duplicates(self):
        path = self.paths[0]
        text = f"SF:{self.root / path}\nDA:1,2\nDA:2,0\nend_of_record\nSF:/vendor/crates/a/src/lib.rs\nDA:2,1\nend_of_record\n"
        mapped = parse_lcov(text, self.root, set(self.paths))
        self.assertEqual(line_rows(mapped), {path: {"executable": [1, 2], "covered": [1]}})
        with self.assertRaises(ValueError):
            parse_lcov(text + text, self.root, set(self.paths))

    def test_union_is_line_identity_and_missing_is_not_zero(self):
        path = self.paths[0]
        a = make_evidence(self.inv, "tests:default", {path: {"executable": [1, 2, 3], "covered": [1, 2]}})
        b = make_evidence(self.inv, "fuzz:sample", {path: {"executable": [2, 3, 4], "covered": [2, 4]}})
        result = combine(self.inv, [a, b], "combined")
        self.assertEqual(result["totals"]["mapped_line_coverage"], {"count": 4, "covered": 3, "percent": 75.0})
        self.assertEqual(result["totals"]["file_states"], {"mapped_executed": 1, "unmapped": 2})
        self.assertIsNone(result["files"][1]["lines"])
        self.assertEqual(result["files"][0]["uncovered_lines"], [3])

    def test_reject_stale_sha_blob_and_duplicate_profile(self):
        path = self.paths[0]
        report = make_evidence(self.inv, "tests:default", {path: {"executable": [1], "covered": [1]}})
        with self.assertRaises(ValueError):
            combine(self.inv, [report, report], "ordinary_tests")
        with self.assertRaises(ValueError):
            combine(self.inv, [{**report, "source_sha": "b" * 40}], "ordinary_tests")
        report["files"][path]["blob"] = "b" * 40
        with self.assertRaises(ValueError):
            combine(self.inv, [report], "ordinary_tests")

    def test_zero_and_absent_metrics_are_distinct(self):
        path = self.paths[0]
        summary = {k: {"count": 2, "covered": 1} for k in ("functions", "regions", "lines")}
        raw = {"type": "llvm.coverage.json.export", "data": [{"files": [{"filename": path, "summary": summary}]}]}
        result = llvm_summary(raw, self.root, set(self.paths))
        self.assertNotIn("branches", result[path])
        evidence = make_evidence(self.inv, "tests:default", {path: {"executable": [], "covered": []}})
        row = combine(self.inv, [evidence], "ordinary_tests")["files"][0]
        self.assertEqual(row["status"], "mapped_no_lines")
        self.assertIsNone(row["lines"]["percent"])

    def test_distinct_llvm_aliases_union_lines_not_function_counts(self):
        path = self.paths[0]
        absolute = str(self.root / path)
        raw = (
            f"SF:{path}\nDA:1,1\nDA:2,0\nend_of_record\n"
            f"SF:{absolute}\nDA:2,4\nDA:3,0\nend_of_record\n"
        )
        aliases = {}
        mapped = parse_lcov(raw, self.root, set(self.paths), aliases)
        self.assertEqual(line_rows(mapped), {path: {"executable": [1, 2, 3], "covered": [1, 2]}})
        self.assertEqual(aliases[path], sorted([path, absolute]))
        summary = {k: {"count": 2, "covered": 1} for k in ("functions", "regions", "lines")}
        records = [{"filename": name, "summary": summary} for name in (path, absolute)]
        export = {"type": "llvm.coverage.json.export", "data": [{"files": records}]}
        details = {}
        self.assertIsNone(llvm_summary(export, self.root, set(self.paths), details)[path])
        self.assertEqual(len(details[path]), 2)
        records.append(records[0])
        with self.assertRaises(ValueError):
            llvm_summary(export, self.root, set(self.paths))
        with self.assertRaises(ValueError):
            parse_lcov(raw + f"SF:{path}\nDA:1,1\nend_of_record\n", self.root, set(self.paths))

    def test_runtime_binary_discovery_includes_custom_cargo_out_paths(self):
        from global_coverage_pg import binary_directories, binaries
        from unittest.mock import patch
        roots = [
            "target/debug/deps",
            "target/debug/build/tor-storage/abcdef/out",
            "target/release/build/tor-web-abcdef/out",
        ]
        for index, name in enumerate(roots):
            path = self.root / name
            path.mkdir(parents=True, exist_ok=True)
            executable = path / ("test-" + str(index))
            executable.write_bytes(b"\x7fELFsynthetic")
            executable.chmod(0o755)
        (self.root / roots[1] / "test-alias").hardlink_to(self.root / roots[0] / "test-0")
        outside = self.root / "outside"
        outside.mkdir()
        (self.root / "target/debug/build/escape").symlink_to(outside, target_is_directory=True)
        self.assertTrue(set(self.root / path for path in roots) <= set(binary_directories(self.root)))
        with patch("global_coverage_pg.subprocess.check_output", return_value="  __llvm_covmap  "):
            self.assertEqual(len(binaries(self.root)), 3)

    def test_runtime_coverage_reuses_existing_suites_and_is_opt_in(self):
        names = {
            "tor-pg-runtime.yml": "run: bash tools/ci_pg_runtime_acceptance.sh",
            "storage-s3.yml": "cargo test -p tor-storage --features s3 --test free_pack_range_s3",
            "tor-cover-s3.yml": "uses: ./.github/actions/pg-cover-s3",
            "tor-paid-grant-e2e.yml": "run: bash tools/ci_paid_e2e_acceptance.sh",
            "tor-pg-rec-browser.yml": "uses: ./.github/actions/pg-rec-browser",
            "tor-pg-reading-analytics.yml": "uses: ./.github/actions/pg-reading-analytics",
        }
        for filename, acceptance in names.items():
            with self.subTest(workflow=filename):
                workflow = (ROOT / ".github/workflows" / filename).read_text()
                self.assertIn("collect_coverage:", workflow)
                self.assertIn("default: false", workflow)
                self.assertIn("github.event_name == 'workflow_dispatch' && inputs.collect_coverage", workflow)
                self.assertIn("github.event_name == 'pull_request' && contains(format('-{0}-', github.head_ref), '-test-coverage-')", workflow)
                self.assertIn('test -z "$PREVIOUS_SHA"', workflow)
                self.assertIn("test ! -e target", workflow)
                self.assertIn("RUSTFLAGS=-C instrument-coverage", workflow)
                self.assertLess(workflow.index("Opt in to coverage before any Rust build"),
                                workflow.index("uses: Swatinem/rust-cache@v2"))
                self.assertLess(workflow.index(acceptance),
                                workflow.index("Collect coverage after successful runtime acceptance"))
                self.assertEqual(workflow.count(acceptance), 1)
                self.assertIn("tor-global-runtime-", workflow)
                self.assertIn("success() &&", workflow)
                self.assertNotIn("pull_request_target", workflow)
        # Exact byte identity of manual and central jobs (except preflight
        # gates) is still enforced by test_ci_workflow_wiring.py.
        integration = (ROOT / ".github/workflows/tor-integration.yml").read_text()
        self.assertEqual(integration.count("Opt in to coverage before any Rust build"), 6)
        self.assertEqual(integration.count("Collect coverage after successful runtime acceptance"), 6)

    def test_analytics_and_rec_profiles_preserve_existing_work(self):
        from global_coverage_pg import PROFILES
        from global_coverage_join import RUNTIME
        self.assertEqual(len(PROFILES), 11)
        self.assertEqual(set(RUNTIME), {"tests:" + profile for profile in PROFILES})
        gate = (
            "((github.event_name == 'workflow_dispatch' && inputs.collect_coverage) || "
            "(github.event_name == 'pull_request' && "
            "contains(format('-{0}-', github.head_ref), '-test-coverage-')))"
        )
        for filename, job, profile in (
            ("tor-pg-rec-browser.yml", "pg-rec-browser", "postgres:rec-${{ matrix.lane }}"),
            ("tor-pg-reading-analytics.yml", "pg-reading-analytics", "postgres:analytics"),
        ):
            for workflow_name in (filename, "tor-integration.yml"):
                with self.subTest(workflow=workflow_name, job=job):
                    workflow = (ROOT / ".github/workflows" / workflow_name).read_text()
                    import re
                    body = re.split(r"\n  [a-z][a-z0-9-]+:\n",
                                    workflow.split("\n  " + job + ":\n", 1)[1], maxsplit=1)[0]
                    self.assertIn("timeout-minutes: ${{ " + gate + " && 75 || 35 }}", body)
                    self.assertIn("if: ${{ !" + gate + " }}", body)
                    self.assertEqual(body.count("uses: ./.github/actions/" + job), 1)
                    self.assertLess(body.index("uses: ./.github/actions/" + job),
                                    body.index("Collect coverage after successful runtime acceptance"))
                    self.assertIn('--profile "' + profile + '"', body)
                    self.assertIn("success() &&", body)

    def test_workflow_isolated_and_not_release_gate(self):
        workflow = (ROOT / ".github/workflows/tor-global-coverage.yml").read_text()
        self.assertIn("profile: [default, s3]", workflow)
        self.assertIn("contents: read", workflow)
        self.assertIn("llvm-tools-preview", workflow)
        self.assertIn("tools/global_coverage_rust_tests.py", workflow)
        self.assertIn("needs: test-coverage", workflow)
        self.assertNotIn("  push:\n", workflow)
        self.assertNotIn("pull_request_target", workflow)
        self.assertNotIn("secrets.", workflow)


if __name__ == "__main__":
    unittest.main()
