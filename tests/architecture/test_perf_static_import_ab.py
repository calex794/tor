"""Guard the bounded advisory import A/B contract."""
from pathlib import Path
import importlib.util
import json
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]


class PerfStaticImportABTests(unittest.TestCase):
    def test_isolated_benchmark_contract(self):
        workflow = (ROOT / ".github/workflows/perf-static-import-ab.yml").read_text()
        for value in ("contents: read", "postgres:18", "127.0.0.1",
                      "BASE_SHA:", "FINAL_SHA:", "RESERVE_SHA:",
                      "path: baseline", "path: finalization", "path: reservation",
                      "persist-credentials: false", "always() && !cancelled()"):
            self.assertIn(value, workflow)
        for value in ("contents: write", "pull_request_target:", "secrets.", "  push:"):
            self.assertNotIn(value, workflow)
        runner = ROOT / "tools/perf_static_bench/run_import_ab.sh"
        subprocess.run(["bash", "-n", str(runner)], check=True)
        for value in ("--release --locked", "pg_stat_statements_reset()",
                      "TEMPLATE tor_ci_seed", "max_connections",):
            if value == "max_connections":
                self.assertIn(".max_connections(1)",
                              (runner.parent / "import_ab.rs").read_text())
            else:
                self.assertIn(value, runner.read_text())
        self.assertIn("for trial in 1 2 3 4", runner.read_text())
        self.assertIn('test "$PGHOST" = 127.0.0.1', runner.read_text())
        self.assertIn("docker inspect", runner.read_text())

    def test_exact_sql_counts_and_missing_evidence(self):
        spec = importlib.util.spec_from_file_location(
            "import_report", ROOT / "tools/perf_static_bench/report.py"
        )
        report = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(report)
        n = 100
        for variant in ("baseline", "optimized"):
            with self.subTest(variant=variant), tempfile.TemporaryDirectory() as temp:
                root = Path(temp)
                folder = root / f"{n}-1-{variant}"
                folder.mkdir()
                (folder / "test.log").write_text(
                    "PERF_AB n=100 bytes=1000 reserve_us=100 checkpoint_us=200 "
                    "finalize_us=300 exact=100"
                )
                (folder / "process.txt").write_text("user_s=0.1\nsystem_s=0.1\nrss_kib=1000\n")
                (folder / "pg-resource.txt").write_text("1000 2000 3000")
                batch = variant == "optimized"
                k = 1 if batch else n
                statements = [
                    ("WITH reserved AS (INSERT INTO free_chapter_import_reservations"
                     if batch else "INSERT INTO free_chapter_import_reservations", k),
                    ("INSERT INTO free_chapter_import_uploads(version_id)", n),
                    ("SELECT r.chapter_id FROM free_chapter_import_reservations r "
                     "JOIN free_chapter_import_uploads u ON true" if batch else
                     "SELECT EXISTS(SELECT 1 FROM free_chapter_import_reservations r "
                     "JOIN free_chapter_import_uploads u ON true)", k),
                    ("INSERT INTO chapters (id)" if batch else "INSERT INTO chapters(id)", k),
                    ("INSERT INTO chapter_versions(id)", k),
                    ("INSERT INTO chapter_version_content_shapes (chapter_id)", k),
                    ("INSERT INTO free_chapter_storage_objects (chapter_id)", k),
                    ("INSERT INTO chapter_publications(chapter_id)", k),
                    ("UPDATE chapters SET visibility=$1", k),
                    ("INSERT INTO chapters_other_table(id)", 2),
                ]
                if not batch:
                    statements.append(("SELECT EXISTS(SELECT 1 FROM free_chapter_import_uploads)", n))
                rows = [{"query": sql, "calls": count, "total_exec_time": 1.0}
                        for sql, count in statements]
                (folder / "pg.json").write_text(json.dumps(rows))
                result = report.parse_run(root, variant, n, 1)
                self.assertEqual(result["changed_sql_calls"], n + 8 if batch else 10 * n)
                rows.pop(0)
                (folder / "pg.json").write_text(json.dumps(rows))
                with self.assertRaises(ValueError):
                    report.parse_run(root, variant, n, 1)


if __name__ == "__main__":
    unittest.main()
