"""Repository-level contract for the independent structural audit."""
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location(
    "validate_ast", ROOT / "tools/perf_static/validate_ast.py"
)
VALIDATOR = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(VALIDATOR)


class PerfStaticAstTests(unittest.TestCase):
    def test_isolated_structural_pilot(self):
        workflow = (ROOT / ".github/workflows/perf-static-pilot.yml").read_text()
        for value in (
            "AST_VERSION: '0.51.3'", "tools/perf_static/**",
            "22803eb0c5bf83164fb7fd76d4721d355ecf0c8466ef47342c1ec7d80897ca47",
            "--entrypoint /tools/ast-grep", ":/rules:ro", "--inspect summary",
            "--json=compact", "--threads 2", "ast-input.sha256",
            "ast-positive ast-negative ast-tor", "validate_ast.py",
        ):
            self.assertIn(value, workflow)
        rules = (ROOT / "tools/perf_static/rules.yml").read_text()
        self.assertEqual(rules.count("severity: warning"), len(VALIDATOR.EXPECTED))
        for rule in VALIDATOR.EXPECTED:
            self.assertEqual(rules.count(f"id: {rule}\n"), 1)
        self.assertNotIn("\nfix:", rules)
        self.assertNotIn("severity: error", rules)

    def test_async_cost_rule_contract(self):
        for rule, count in (
            ("tor-http-s3-client-in-async", 4),
            ("tor-sync-lock-like-in-async", 2),
            ("tor-spawn-blocking-in-loop", 2),
            ("tor-begin-awaited-in-loop", 1),
        ):
            self.assertEqual(VALIDATOR.EXPECTED[rule], count)
        self.assertEqual(sum(VALIDATOR.EXPECTED.values()), 17)
        negative = (ROOT / "tools/perf_static/negative.rs").read_text()
        self.assertIn("lock.lock().await", negative)
        self.assertIn("let tx = pool.begin().await", negative)
        self.assertIn("let _client = client.clone()", negative)

    def test_coverage_validation_fails_closed(self):
        with tempfile.TemporaryDirectory() as temp:
            report = Path(temp)
            stdout = report / "sample.stdout"
            stderr = report / "sample.stderr"
            stdout.write_text("[]")
            stderr.write_text("sg: summary|file: scannedFileCount=1,skippedFileCount=0\n"
                              f"sg: summary|rule: effectiveRuleCount={len(VALIDATOR.EXPECTED)},"
                              "skippedRuleCount=0\n")
            self.assertFalse(VALIDATOR.load_scan(report, "sample", {"sample.rs"}))
            with self.assertRaises(ValueError):
                VALIDATOR.load_scan(report, "sample", {"sample.rs", "absent.rs"})
            row = {
                "ruleId": "tor-sqlx-query-in-loop", "severity": "warning",
                "file": "/src/sample.rs",
                "range": {"byteOffset": {"start": 10, "end": 20}},
            }
            stdout.write_text(json.dumps([row]))
            self.assertEqual(VALIDATOR.load_scan(report, "sample", {"sample.rs"}),
                             {"tor-sqlx-query-in-loop": 1})
            stdout.write_text(json.dumps([row, row]))
            with self.assertRaises(ValueError):
                VALIDATOR.load_scan(report, "sample", {"sample.rs"})
            stdout.write_text(json.dumps([{**row, "file": "/src/other.rs"}]))
            with self.assertRaises(ValueError):
                VALIDATOR.load_scan(report, "sample", {"sample.rs"})
            stdout.write_text("[]")
            stderr.write_text(stderr.read_text() + "unexpected warning\n")
            with self.assertRaises(ValueError):
                VALIDATOR.load_scan(report, "sample", {"sample.rs"})


if __name__ == "__main__":
    unittest.main()
