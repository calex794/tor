"""Evidence regression controls; these do not substitute for real tool runs."""
import json
from pathlib import Path
import tempfile
import unittest

from perf_static.compiler_report import clippy_report, rapx_report, RAPX_KEYS


class CompilerReportTests(unittest.TestCase):
    def setUp(self):
        self.metadata = {"packages": [{"name": "a", "id": "id-a"}]}
        self.artifact = {
            "reason": "compiler-artifact", "package_id": "id-a",
            "target": {"kind": ["lib"]}, "fresh": False,
        }
        self.finished = {"reason": "build-finished", "success": True}

    def lint(self, code, line=3):
        return {
            "reason": "compiler-message", "package_id": "id-a",
            "message": {
                "level": "warning", "code": {"code": code}, "message": "candidate",
                "spans": [{
                    "file_name": "src/lib.rs", "line_start": line,
                    "column_start": 5, "is_primary": True,
                }],
            },
        }

    def clippy(self, rows, control=False):
        return clippy_report(map(json.dumps, rows), self.metadata, ["a"], control)

    def test_complete_zero_requires_fresh_analysis(self):
        self.assertEqual(self.clippy([self.artifact, self.finished])["status"], "MEASURED")
        for rows in ([self.finished], [self.artifact],
                     [{**self.artifact, "fresh": True}, self.finished],
                     [self.artifact, {"reason": "build-finished", "success": False}]):
            with self.assertRaises(ValueError):
                self.clippy(rows)

    def test_selected_lint_control_exact_location(self):
        hit = self.lint("clippy::format_push_string")
        self.assertEqual(
            len(self.clippy([hit, self.artifact, self.finished], True)["findings"]), 1
        )
        with self.assertRaises(ValueError):
            self.clippy([self.lint("clippy::format_push_string", 6),
                         self.artifact, self.finished], True)

    def test_unknown_lint_and_wrong_package_fail(self):
        with self.assertRaises(ValueError):
            self.clippy([self.lint("unknown_lints"), self.artifact, self.finished])
        with self.assertRaises(ValueError):
            self.clippy([{**self.artifact, "package_id": "id-b"}, self.finished])

    def test_rapx_stats_required_and_validated(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            with self.assertRaises(ValueError):
                rapx_report(directory, "")
            data = dict.fromkeys(RAPX_KEYS, 0)
            data["Functions checked"] = 2
            path = directory / "stats-1.json"
            path.write_text(json.dumps(data))
            self.assertEqual(rapx_report(directory, "")["counts"]["Optimization findings"], 0)
            with self.assertRaises(ValueError):
                rapx_report(directory, "RAPx|ERROR| failed")
            data["Bounds checking"] = 1
            path.write_text(json.dumps(data))
            with self.assertRaises(ValueError):
                rapx_report(directory, "")
            data["Optimization findings"] = 1
            path.write_text(json.dumps(data))
            self.assertEqual(rapx_report(
                directory, "Proved redundant bounds check: proved_loop_exit", True
            )["counts"]["Bounds checking"], 1)
            with self.assertRaises(ValueError):
                rapx_report(directory, "Proved redundant bounds check: wrong", True)
            (directory / "stats-2.json").write_text(json.dumps(data))
            with self.assertRaises(ValueError):
                rapx_report(directory, "")


if __name__ == "__main__":
    unittest.main()
