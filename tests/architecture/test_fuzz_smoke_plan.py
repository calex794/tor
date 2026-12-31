"""PR target selection: shared, indirect, unknown and release cases."""
from pathlib import Path
import json
import sys
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "fuzz/tools"))
from smoke_plan import changed_paths, dependency_scopes, plan, reviewed_blobs, target_names


class FuzzSmokePlanTests(unittest.TestCase):
    def setUp(self):
        self.names = target_names()
        scope = json.loads((ROOT / "fuzz/manifests/smoke-scope-v1.json").read_text())
        self.roots = scope["roots"]
        self.scopes = {name: {p.removeprefix("tor-") for p in roots}
                       for name, roots in self.roots.items()}

    def choose(self, paths, **kwargs):
        return plan(self.names, paths, self.scopes, kwargs.pop("event", "pull_request"), **kwargs)

    def test_book_change_with_downstream_web_and_governance(self):
        p = self.choose(["crates/books/src/repositories/translation_team_books.rs",
                         "crates/web/tests/s033_personal_http_pg/s028_team_assignment.rs",
                         "tools/check_ril_governance.py"])
        self.assertEqual(set(p["targets"]), {"import_text", "import_zip", "import_docx"})
        self.assertFalse(p["coverage"])
        self.assertFalse(p["all_targets"])

    def test_cross_domain_harness_dependencies(self):
        p = self.choose(["crates/storage/src/services/crypto.rs"])
        self.assertEqual(set(p["targets"]), {"encrypted_pack", "crypto_envelope",
                         "free_pack_proof", "finance_commands", "recommendation_feedback",
                         "mail_feedback"})
        p = self.choose(["crates/commerce/src/domain/money.rs"])
        self.assertTrue({"finance_commands", "finance_allocation", "direct_entitlement",
                         "reading_progress", "recommendation_feedback", "search_filters",
                         "editorial_commands"}.issubset(p["targets"]))

    def test_full_main_manual_and_coverage_infrastructure(self):
        for event, path, branch in (
            ("push", "crates/books/src/lib.rs", ""),
            ("workflow_dispatch", "crates/books/src/lib.rs", ""),
            ("pull_request", "fuzz/tools/smoke_plan.py", ""),
            ("pull_request", "tools/global_coverage_join.py", ""),
            ("pull_request", "crates/books/src/lib.rs", "test/global-06-test-coverage"),
        ):
            with self.subTest(event=event, path=path):
                p = self.choose([path], event=event, head_ref=branch)
                self.assertEqual(p["targets"], self.names)
                self.assertTrue(p["coverage"])

    def test_fallbacks_never_omit_targets(self):
        for paths in (["Cargo.lock"], ["crates/contracts/src/lib.rs"],
                      ["crates/books/src/lib.rs", "unknown.file"], [],
                      ["crates/web/src/lib.rs"]):
            self.assertEqual(self.choose(paths)["targets"], self.names)
        self.assertEqual(self.choose(None)["targets"], self.names)
        self.assertTrue(self.choose(None)["coverage"])
        self.assertEqual(self.choose(["crates/books/src/lib.rs"], reviewed=False)["targets"],
                         self.names)

    def test_locked_dependency_graph_transitive_and_unknown(self):
        def pkg(name):
            return {"id": name, "name": "tor-" + name, "source": None,
                    "manifest_path": str(ROOT / "crates" / name / "Cargo.toml")}
        metadata = {"packages": [pkg(n) for n in ("books", "storage", "contracts")],
                    "resolve": {"nodes": [
                        {"id": "books", "dependencies": ["storage"]},
                        {"id": "storage", "dependencies": ["contracts"]},
                        {"id": "contracts", "dependencies": []},
                    ]}}
        self.assertEqual(dependency_scopes(metadata, {"import": ["tor-books"]}, ["import"]),
                         {"import": {"books", "storage", "contracts"}})
        with self.assertRaises((KeyError, ValueError)):
            dependency_scopes(metadata, {"import": ["tor-unknown"]}, ["import"])

    def test_exact_merge_identity_and_rename_paths(self):
        base, head = "a" * 40, "b" * 40
        with patch("smoke_plan.git", side_effect=[
            (base + " " + head + "\n").encode(),
            b"crates/books/old.rs\0crates/storage/new.rs\0",
        ]) as git:
            self.assertEqual(changed_paths(base, head),
                             ["crates/books/old.rs", "crates/storage/new.rs"])
            self.assertIn("--no-renames", git.call_args_list[1].args)
        with patch("smoke_plan.git", return_value=(head + " " + base).encode()):
            with self.assertRaises(ValueError):
                changed_paths(base, head)

    def test_reviewed_blob_parser(self):
        with patch("smoke_plan.git", return_value=b"100644 blob " + b"a" * 40 +
                   b"\tfuzz/src/lib.rs\0"):
            self.assertEqual(reviewed_blobs(), {"fuzz/src/lib.rs": "a" * 40})
        with patch("smoke_plan.git", return_value=b"120000 blob " + b"a" * 40 +
                   b"\tfuzz/src/lib.rs\0"):
            with self.assertRaises(ValueError):
                reviewed_blobs()


if __name__ == "__main__":
    unittest.main()
