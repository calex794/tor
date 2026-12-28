"""Focused regression checks for lexical context reporting."""
import importlib.util
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location(
    "context_report", ROOT / "tools/perf_static/context_report.py"
)
REPORT = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(REPORT)


def row(rule, start, end, text="", labels=(), file="/src/crates/a/src/test.rs"):
    return {"ruleId": rule, "file": file, "text": text,
            "range": {"byteOffset": {"start": start, "end": end},
                      "start": {"line": 0, "column": 0}},
            "labels": list(labels)}


def label(start, end, text):
    return {**row("", start, end, text), "style": "secondary"}


class PerfStaticContextTests(unittest.TestCase):
    def test_inventory_and_no_auto_fix(self):
        rules = (ROOT / "tools/perf_static/context.yml").read_text()
        for rule in REPORT.EXPECTED:
            self.assertEqual(rules.count(f"id: {rule}\n"), 1)
        self.assertNotIn("\nfix:", rules)
        workflow = (ROOT / ".github/workflows/perf-static-pilot.yml").read_text()
        for value in ("ast-context-control", "ast-context", "/rules/context.yml",
                      "context_report.py", "ast-input.sha256"):
            self.assertIn(value, workflow)

    def test_header_and_test_scope_stay_in_report(self):
        loop = label(0, 100, "for item in items {}")
        a = row("tor-sqlx-query-in-loop", 5, 10, labels=[loop])
        b = row("tor-sqlx-query-in-loop", 20, 25, labels=[loop])
        ctx = [row("tor-for-iterator-sqlx", 5, 10),
               row("tor-test-module", 15, 30)]
        result = REPORT.analyze([a, b], ctx)
        self.assertEqual(result["direct_counts"],
                         {"explicit_test": 1, "iterator_once_per_entry": 1})
        self.assertEqual(len(result["direct_loop_groups"]), 1)

    def test_name_join_is_advisory_and_deduplicates_direct_call(self):
        definition = row("tor-effect-sqlx-function", 0, 80,
                         labels=[label(3, 10, "fetch_x")])
        call = row("tor-awaited-loop-call", 100, 120,
                   labels=[label(100, 107, "fetch_x"),
                           label(90, 150, "for item in items {}")])
        result = REPORT.analyze([], [definition, call])
        self.assertEqual(result["indirect_candidates"][0]["tier"], "unique_same_crate")
        direct = row("tor-sqlx-query-in-loop", 102, 110,
                     labels=[label(90, 150, "for item in items {}")])
        result = REPORT.analyze([direct], [definition, call])
        self.assertFalse(result["indirect_candidates"])
        self.assertEqual(result["awaited_counts"]["already_direct"], 1)


if __name__ == "__main__":
    unittest.main()
