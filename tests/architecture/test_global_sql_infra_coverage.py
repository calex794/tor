"""GLOBAL-05A: no false migration or infrastructure coverage claims."""
import hashlib
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from global_coverage_sql_infra import build_report, syntax_evidence  # noqa: E402


class GlobalSQLInfraCoverageTests(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.root = Path(work.name).resolve()
        self.rows = []
        self.migrations = [
            "migrations/202601010001_first.sql",
            "migrations/202601010002_next.sql",
        ]
        for path in self.migrations:
            self.add(path, "sql_migration", b"SELECT 1;\n")
        self.add("tools/demo.py", "tooling", b"assert True\n")
        self.add("ops/example.conf", "operator", b"configuration\n")
        self.add("tests/postgres/fixture.sql", "test_infrastructure", b"SELECT 2;\n")
        self.add("scripts/custom.sh", "repository_other", b"#!/bin/bash\ntrue\n")
        self.inv = {"source_sha": "a" * 40, "files": self.rows}
        self.ledgers = {lane: list(self.migrations) for lane in ("fresh", "upgrade")}

    def add(self, path, category, data):
        file = self.root / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_bytes(data)
        blob = hashlib.sha1(
            b"blob " + str(len(data)).encode("ascii") + b"\0" + data,
            usedforsecurity=False,
        ).hexdigest()
        self.rows.append(dict(path=path, category=category, blob=blob, mode="100644"))

    def test_application_receipts_and_unmeasured_paths_are_distinct(self):
        report = build_report(self.inv, self.root, self.ledgers)
        summary = report["summary"]
        self.assertEqual(summary["fresh_applied"], 2)
        self.assertEqual(summary["upgrade_applied"], 2)
        self.assertEqual(summary["file_states"], {
            "applied_both_lanes": 2, "not_measured": 2, "syntax_checked": 2,
        })
        fixture = next(r for r in report["files"] if r["path"].endswith("fixture.sql"))
        self.assertEqual(fixture["status"], "not_measured")
        self.assertNotIn("percent", summary)

    def test_reject_missing_duplicate_reordered_and_unknown_migrations(self):
        first, second = self.migrations
        for invalid in ([first], [first, second, second], [second, first], [first, "unknown.sql"]):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                build_report(self.inv, self.root, {**self.ledgers, "upgrade": invalid})
        with self.assertRaises(ValueError):
            build_report(self.inv, self.root, {"fresh": self.migrations})

    def test_reject_changed_source_and_symlink(self):
        file = self.root / self.migrations[0]
        file.write_text("SELECT 999;")
        with self.assertRaises(ValueError):
            build_report(self.inv, self.root, self.ledgers)
        file.unlink()
        file.symlink_to(self.root / self.migrations[1])
        with self.assertRaises(ValueError):
            build_report(self.inv, self.root, self.ledgers)

    def test_syntax_check_does_not_execute_and_preserves_errors(self):
        target = self.root / "should-not-exist"
        code = ("open(" + repr(str(target)) + ", 'w').close()").encode()
        self.assertEqual(syntax_evidence("test.py", code), ("syntax_checked", "python_ast"))
        shell = ("#!/bin/bash\n touch '" + str(target) + "'\n").encode()
        self.assertEqual(syntax_evidence("test.sh", shell), ("syntax_checked", "bash_parse"))
        self.assertFalse(target.exists())
        self.assertEqual(syntax_evidence("test.py", b"def :"), ("syntax_failed", "python_ast"))
        self.assertEqual(syntax_evidence("test.sh", b"#!/bin/bash\nif"), ("syntax_failed", "bash_parse"))
        self.assertEqual(syntax_evidence("script.js", b"whatever"), ("not_measured", None))

    def test_failed_apply_does_not_record_evidence(self):
        source = ROOT / "tests/postgres/verify-migrations.sh"
        first, second = [str(self.root / p) for p in self.migrations]
        command = (
            'source "$1"; shift; '
            'psql() { return 7; }; '
            'if apply tor_migrations_fresh "$@"; then exit 99; else test "$?" = 7; fi'
        )
        env = dict(os.environ, TOR_SQL_COVERAGE_DIR=str(self.root))
        subprocess.run(["bash", "-c", command, "test", str(source), first, second],
                       check=True, env=env, timeout=10)
        receipt = self.root / "tor_migrations_fresh.applied"
        self.assertFalse(receipt.exists())
        command = 'source "$1"; shift; psql() { return 0; }; apply tor_migrations_fresh "$@"'
        subprocess.run(["bash", "-c", command, "test", str(source), first, second],
                       check=True, env=env, timeout=10)
        self.assertEqual(receipt.read_text().splitlines(), [first, second])

    def test_workflows_reuse_successful_migration_acceptance(self):
        for name in ("postgres-migrations.yml", "tor-integration.yml"):
            workflow = (ROOT / ".github/workflows" / name).read_text()
            start = workflow.index("Enable migration application evidence")
            run = workflow.index("run: bash tests/postgres/verify-migrations.sh")
            report = workflow.index("Report SQL application and infrastructure syntax evidence")
            upload = workflow.index("Retain SQL and infrastructure evidence")
            self.assertLess(start, run)
            self.assertLess(run, report)
            self.assertLess(report, upload)
            self.assertEqual(workflow.count("run: bash tests/postgres/verify-migrations.sh"), 1)
            self.assertIn("success() &&", workflow[report:upload])
            self.assertIn("default: false", workflow)


if __name__ == "__main__":
    unittest.main()
