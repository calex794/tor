"""Validate raw counts, extraction uncertainty and non-disclosure."""
import copy
import io
import json
from pathlib import Path
import tempfile
import unittest

from codeql_quality_summary import report, scalar_bqrs, severity, summarize, write_summary


def fixture():
    return {
        "version": "2.1.0",
        "runs": [{
            "tool": {
                "driver": {
                    "name": "CodeQL command-line toolchain",
                    "version": "2.27.7",
                    "rules": [
                        {"id": "rust/sql-injection", "properties": {"security-severity": "8.8"}},
                        {"id": "rust/xss", "properties": {"security-severity": "6.1"}},
                    ],
                },
                "extensions": [{"rules": [
                    {"id": "rust/insecure-cookie", "properties": {"security-severity": "3.5"}},
                    {"id": "rust/sql-injection"},
                ]}],
            },
            "results": [
                {"ruleId": "rust/sql-injection", "message": {"text": "PRIVATE"},
                 "locations": [{"physicalLocation": {"artifactLocation": {"uri": "PRIVATE"}}}]},
                {"ruleId": "rust/sql-injection", "suppressions": [{"kind": "inSource"}]},
                {"ruleId": "rust/xss", "kind": "review"},
            ],
            "invocations": [{"toolExecutionNotifications": [
                {"descriptor": {"id": "rust/diagnostics/extraction-errors"},
                 "level": "error", "message": {"text": "PRIVATE"}},
            ]}],
        }],
    }


class CodeQLQualitySummaryTests(unittest.TestCase):
    def test_counts_include_zero_and_do_not_leak(self):
        data = summarize(fixture())
        self.assertEqual(data["raw_results"], 3)
        self.assertEqual(data["suppressed_raw_results"], 1)
        self.assertEqual(data["non_fail_kind_raw_results"], 1)
        self.assertEqual(data["results_by_security_severity"],
                         {"critical": 0, "high": 2, "medium": 1, "low": 0, "unknown": 0})
        self.assertEqual([x["raw_results"] for x in data["results_by_rule"]], [0, 2, 1])
        self.assertEqual(data["notification_levels"], {"error": 1})
        self.assertNotIn("PRIVATE", json.dumps(data))

    def test_semantic_version_and_rule_reference(self):
        doc = fixture()
        run = doc["runs"][0]
        driver = run["tool"]["driver"]
        driver["semanticVersion"] = driver.pop("version")
        result = run["results"][0]
        result["rule"] = {"id": result.pop("ruleId")}
        data = summarize(doc)
        self.assertEqual(data["codeql_version"], "2.27.7")
        self.assertEqual(data["raw_results"], 3)
        result["ruleId"] = "rust/xss"
        with self.assertRaises(ValueError):
            summarize(doc)

    def test_zero_is_not_missing(self):
        doc = fixture()
        doc["runs"][0]["results"] = []
        self.assertEqual(summarize(doc)["raw_results"], 0)
        del doc["runs"][0]["results"]
        with self.assertRaises(ValueError):
            summarize(doc)

    def test_wrong_rule_and_multiple_runs_are_rejected(self):
        doc = fixture()
        doc["runs"][0]["results"][0]["ruleId"] = "rust/not-a-rule"
        with self.assertRaises(ValueError):
            summarize(doc)
        doc = fixture()
        doc["runs"].append(copy.deepcopy(doc["runs"][0]))
        with self.assertRaises(ValueError):
            summarize(doc)
        doc = fixture()
        doc["runs"][0]["tool"]["driver"]["rules"][0]["id"] = "rust/unsafe\nPRIVATE"
        with self.assertRaises(ValueError):
            summarize(doc)

    def test_severity_and_metric_validation(self):
        for value, expected in ((None, "unknown"), ("NaN", "unknown"),
                                ("9.0", "critical"), (10.1, "unknown"),
                                (7, "high"), (4, "medium"), (0.1, "low")):
            self.assertEqual(severity({"properties": {"security-severity": value}}), expected)
        self.assertEqual(scalar_bqrs({"#select": {"tuples": [[1901]]}}), 1901)
        for tuples in ([], [[0, 1]], [[True]], [[-1]], [[1], [2]]):
            with self.assertRaises(ValueError):
                scalar_bqrs({"#select": {"tuples": tuples}})

    def test_missing_extraction_is_unknown_and_summary_is_safe(self):
        with tempfile.TemporaryDirectory() as path:
            root = Path(path)
            (root / "rust.sarif").write_text(json.dumps(fixture()))
            data = report(root, "a" * 40)
            self.assertEqual(data["extraction_status"], "unknown")
            self.assertIsNone(data["extraction"]["extracted_with_errors_or_warnings"])
            summary = io.StringIO()
            write_summary(data, summary)
            self.assertNotIn("PRIVATE", summary.getvalue())
            self.assertIn("unavailable", summary.getvalue())
            self.assertIn("not confirmed vulnerabilities", summary.getvalue())
            (root / "extra.sarif").write_text(json.dumps(fixture()))
            with self.assertRaises(ValueError):
                report(root, "a" * 40)


if __name__ == "__main__":
    unittest.main()
