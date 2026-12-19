"""Reject misleading empty, partial or malformed analyzer results."""
import unittest

from quality_audit import (
    check_squawk_index_control, machete_count, metrics_rows, squawk_count,
)


class QualityAuditTests(unittest.TestCase):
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
