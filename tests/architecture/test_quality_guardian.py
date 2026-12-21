"""QUALITY operator audit: read-only boundary and honest result semantics."""
import json
from pathlib import Path
import subprocess
import sys
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
import quality_guardian as guardian


def report(group):
    return [
        dict(check_id=name, examined=0, findings=0, limited=False, state="observed")
        for name in sorted(guardian.RULES[group])
    ]


def output(rows):
    return "\n".join(json.dumps(row) for row in rows)


class QualityGuardianTests(unittest.TestCase):
    def test_sql_groups_are_single_read_only_statements(self):
        for group in guardian.RULES:
            with self.subTest(group=group):
                sql = "\n".join(line.split("--", 1)[0] for line in guardian.query(group).splitlines())
                self.assertTrue(sql.lstrip().startswith("WITH "))
                self.assertEqual(sql.count(";"), 1)
                self.assertNotRegex(
                    sql.lower(),
                    r"\b(insert|update|delete|truncate|alter|drop|create|grant|revoke|copy|call)\b",
                )

    def test_missing_duplicate_and_fabricated_findings_are_rejected(self):
        rows = report("flow")
        for invalid in [rows[:-1], rows[:-1] + [rows[0]]]:
            with self.assertRaises(ValueError):
                guardian.parse("flow", output(invalid))
        for bad in [
            dict(examined=-1),
            dict(examined=True),
            dict(findings=1),
            dict(state="pending", findings=0),
            dict(state="incomplete", findings=0),
            dict(limited=0),
            dict(state="healthy"),
        ]:
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                guardian.parse("flow", output([dict(rows[0], **bad), *rows[1:]]))

    def test_pending_scope_preserves_unknown_instead_of_zero(self):
        rows = report("flow")
        rows[0].update(state="pending", findings=None)
        self.assertEqual(guardian.parse("flow", output(rows)), rows)

    @patch.object(guardian.subprocess, "run")
    def test_history_is_opt_in_serial_and_preserves_a_missing_verdict(self, run):
        self.assertNotIn("history", guardian.STANDARD)
        self.assertEqual(set(guardian.STANDARD), set(guardian.RULES) - {"history"})
        run.return_value = subprocess.CompletedProcess(
            [], 0, stdout=output(report("history")), stderr="")
        self.assertEqual(guardian.run_group("history")["state"], "measured")
        options = run.call_args.kwargs["env"]["PGOPTIONS"]
        self.assertIn("max_parallel_workers_per_gather=0", options)
        self.assertIn("statement_timeout=2000", options)
        run.side_effect = subprocess.TimeoutExpired("psql", 7)
        self.assertEqual(guardian.run_group("history"),
                         {"group": "history", "state": "unavailable", "checks": []})

    @patch.object(guardian.subprocess, "run")
    def test_real_command_has_bounded_read_only_snapshot(self, run):
        run.return_value = subprocess.CompletedProcess(
            [], 0, stdout=output(report("finance")), stderr="private connection details"
        )
        result = guardian.run_group("finance")
        self.assertEqual(result["state"], "measured")
        self.assertNotIn("private connection", str(result))
        args, kwargs = run.call_args
        self.assertEqual(args[0], guardian.PSQL)
        self.assertIn("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;", kwargs["input"])
        self.assertTrue(kwargs["input"].endswith("ROLLBACK;\n"))
        self.assertIn("default_transaction_read_only=on", kwargs["env"]["PGOPTIONS"])
        self.assertIn("statement_timeout=2000", kwargs["env"]["PGOPTIONS"])
        self.assertIn("lock_timeout=250", kwargs["env"]["PGOPTIONS"])
        self.assertEqual(kwargs["timeout"], 7)
        self.assertIn("-w", args[0])

    @patch.object(guardian.subprocess, "run")
    def test_failed_or_partial_group_is_unavailable_without_error_payload(self, run):
        expected = {"group": "storage", "state": "unavailable", "checks": []}
        run.return_value = subprocess.CompletedProcess(
            [], 1, stdout=output(report("storage")), stderr="private database error"
        )
        self.assertEqual(guardian.run_group("storage"), expected)
        run.return_value = subprocess.CompletedProcess([], 0, stdout="{}")
        self.assertEqual(guardian.run_group("storage"), expected)
        run.side_effect = subprocess.TimeoutExpired("psql", 7)
        self.assertEqual(guardian.run_group("storage"), expected)


if __name__ == "__main__":
    unittest.main()
