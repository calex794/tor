import unittest
from pathlib import Path

from rust_modernization_audit import parse_diagnostics, review_queue, scan_text, source_kind


class ModernizationAuditTests(unittest.TestCase):
    def test_inventory_locations_and_categories(self):
        rows = scan_text("crates/books/src/lib.rs", "#[async_trait::async_trait]\n"
                         "if let Some(x) = y { x.clone(); x.clone(); }\n"
                         "let z = values.split_at_mut(2);\n")
        self.assertEqual([(r["rule"], r["line"]) for r in rows],
                         [("async-trait", 1), ("if-let", 2), ("clone", 2),
                          ("clone", 2), ("split-at-mut", 3)])
        self.assertEqual(source_kind("crates/web/tests/a.rs"), "test-bench-example")
        self.assertEqual(source_kind("tools/perf_static/positive.rs"), "tool-or-fixture")
        self.assertEqual(scan_text("x.rs", "let x = cloned + match_count;"), [])

    def test_diagnostics_dedup_and_workspace_filter(self):
        msg = {"reason": "compiler-message", "package_id": "workspace",
               "message": {"code": {"code": "clippy::redundant_clone"},
                           "level": "warning", "message": "redundant",
                           "spans": [{"file_name": "/repo/crates/web/src/lib.rs",
                                      "is_primary": True, "line_start": 3,
                                      "column_start": 4}]}}
        artifact = {"reason": "compiler-artifact", "package_id": "workspace",
                    "target": {"name": "tor-web", "kind": ["lib"]}}
        rows, finished, targets, external = parse_diagnostics(
            [msg, msg, dict(msg, package_id="dependency"), artifact,
             {"reason": "build-finished", "success": True}], {"workspace"}, Path("/repo"))
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows[0]["emissions"], 2)
        self.assertEqual(rows[0]["path"], "crates/web/src/lib.rs")
        self.assertEqual(finished, [True])
        self.assertEqual(len(targets), 1)
        self.assertEqual(external, 1)

    def test_review_groups_do_not_promote_cosmetic_diagnostics(self):
        rows = [
            {"code": "if_let_rescope", "path": "crates/books/src/lib.rs",
             "line": 7, "column": 1},
            {"code": "clippy::cast_sign_loss", "path": "crates/commerce/tests/a.rs",
             "line": 8, "column": 2},
            {"code": "clippy::missing_errors_doc", "path": "crates/web/src/lib.rs",
             "line": 9, "column": 3},
            {"code": "no-code", "path": "", "line": 0, "column": 0},
        ]
        queue, summary = review_queue(rows)
        self.assertEqual(len(queue), 2)
        self.assertEqual(queue[0]["review_group"], "edition-compatibility")
        self.assertEqual(queue[0]["domain"], "books")
        self.assertEqual(queue[1]["kind"], "test-bench-example")
        self.assertEqual(summary["by_group"], {
            "edition-compatibility": 1, "numeric-review": 1, "other": 2,
        })

    def test_incomplete_stream_not_success(self):
        rows, finished, targets, external = parse_diagnostics(
            [{"reason": "build-finished", "success": False}], {"workspace"}, Path("/repo"))
        self.assertEqual(finished, [False])
        self.assertEqual(targets, set())
        self.assertEqual(rows, [])
        self.assertEqual(external, 0)


if __name__ == "__main__":
    unittest.main()
