"""Reject misleading empty, partial or malformed analyzer results."""
from pathlib import Path
import unittest

from quality_audit import (
    geiger_gaps, check_squawk_index_control, machete_count, metrics_rows, squawk_count,
)


class QualityAuditTests(unittest.TestCase):
    def test_geiger_separates_inputs_and_does_not_hide_rust_gaps(self):
        roots = (Path("/src"), Path("/target"), Path("/cargo/registry"))
        paths = ["/src/read.sql", "/src/page.html", "/target/build/out.rs",
                 "/cargo/registry/lib.rs", "/src/crates/a.rs", "/other/mod.rs"]
        gaps = geiger_gaps(paths, "Failed to parse file: fragment.rs", *roots)
        self.assertEqual(gaps, dict(non_rust_inputs=2, generated_rust=1,
                                    dependency_rust=1, workspace_rust=1,
                                    unknown_inputs=1, parser_failures=1))
        for bad in ["", "relative.rs", "/target/../src/a.rs", 12]:
            with self.assertRaises(ValueError):
                geiger_gaps([bad], "", *roots)

    def test_machete_exit_contract(self):
        data = {"crates": [{"manifest_path": "crates/a/Cargo.toml", "unused": ["serde"]}]}
        self.assertEqual(machete_count(data, 1), 1)
        self.assertEqual(machete_count({}, 0), 0)
        for report, code in (({}, 1), (data, 0), ({}, 2), ({"other": []}, 0)):
            with self.assertRaises(ValueError):
                machete_count(report, code)

    def test_squawk_distinguishes_parse_errors(self):
        warning = {"file": "a.sql", "rule_name": "require-concurrent-index-creation", "level": "Warning"}
        error = {"file": "b.sql", "rule_name": "syntax-error", "level": "Error"}
        self.assertEqual(squawk_count([warning, error], 1), (1, 1))
        self.assertEqual(squawk_count([], 0), (0, 0))
        for report, code in (([], 1), ([warning], 0), ([{}], 1)):
            with self.assertRaises(ValueError):
                squawk_count(report, code)

    def test_squawk_control_checks_target_rule_without_suppressing_others(self):
        blocking = {"file": "a.sql", "rule_name": "require-concurrent-index-creation", "level": "Warning"}
        other = {"file": "a.sql", "rule_name": "require-lock-timeout", "level": "Warning"}
        parse = {"file": "a.sql", "rule_name": "syntax-error", "level": "Error"}
        check_squawk_index_control([blocking, other], 1, True)
        check_squawk_index_control([other], 1, False)
        check_squawk_index_control([], 0, False)
        for report, expected in (([other], True), ([blocking], False), ([parse], False)):
            with self.assertRaises(ValueError):
                check_squawk_index_control(report, 1, expected)

    def test_nested_function_metrics(self):
        data = {"metrics": {}, "spaces": [
            {"kind": "function", "name": "f", "start_line": 3,
             "metrics": {"cyclomatic": {"sum": 2}, "cognitive": {"sum": 1}},
             "spaces": []}]}
        self.assertEqual(metrics_rows(data, "a.rs"), [
            {"path": "a.rs", "name": "f", "line": 3, "cyclomatic": 2, "cognitive": 1}])
        with self.assertRaises(ValueError):
            metrics_rows({}, "a.rs")


if __name__ == "__main__":
    unittest.main()
