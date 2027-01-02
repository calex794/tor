"""Negative tests: a new unclassified route cannot silently enter TOR."""
from __future__ import annotations

from pathlib import Path
import shutil
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
from check_ril_routes import check  # noqa: E402
from ril_route_registry import REGISTRY_DIR, registry_rows  # noqa: E402


class RilCoverageTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        for src in (ROOT / "crates").glob("*/src/**/*.rs"):
            dst = self.root / src.relative_to(ROOT)
            dst.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(src, dst)
        shutil.copytree(ROOT / REGISTRY_DIR, self.root / REGISTRY_DIR)

    def mutate(self, file: str, old: str, new: str):
        target = self.root / file
        text = target.read_text(encoding="utf-8")
        self.assertIn(old, text)
        target.write_text(text.replace(old, new, 1), encoding="utf-8")

    def test_current_registered_routes_are_covered(self):
        self.assertEqual([], check(self.root))

    def test_new_route_requires_taxonomy_and_classifier(self):
        self.mutate(
            "crates/web/src/lib.rs",
            '.route("/catalog", get(catalog_http::catalog))',
            '.route("/catalog", get(catalog_http::catalog))'
            '.route("/new/{id}", get(catalog))',
        )
        self.assertTrue(any("missing RIL taxonomy" in error and "/new/{id}" in error
                            for error in check(self.root)))

    def test_missing_declared_method_is_detected(self):
        self.mutate(
            str(REGISTRY_DIR / "00-baseline.tsv"),
            "/login\tPOST\t",
            "/login\tPATCH\t",
        )
        errors = check(self.root)
        self.assertIn("missing RIL taxonomy for Axum route: POST /login", errors)
        self.assertIn("stale RIL taxonomy without Axum route: PATCH /login", errors)

    def test_cross_domain_duplicate_is_detected(self):
        (self.root / REGISTRY_DIR / "20-books.tsv").write_text(
            "/login\tGET\t/login/\tExact\tPage\tAuth\tRead\n", encoding="utf-8")
        self.assertTrue(any("duplicate route/method" in error for error in check(self.root)))

    def test_domain_files_are_discovered_without_editing_global_registry(self):
        (self.root / REGISTRY_DIR / "20-books.tsv").write_text(
            "/new\tGET\t/new/\tExact\tPage\tCatalog\tRead\n", encoding="utf-8")
        self.assertEqual(registry_rows(self.root)[-1][:2], ("/new", "GET"))
        self.assertIn("stale RIL taxonomy without Axum route: GET /new", check(self.root))

    def test_missing_registry_and_unreviewed_files_fail_closed(self):
        (self.root / REGISTRY_DIR / "00-baseline.tsv").unlink()
        self.assertTrue(any("missing baseline" in error for error in check(self.root)))
        shutil.copy2(ROOT / REGISTRY_DIR / "00-baseline.tsv", self.root / REGISTRY_DIR)
        (self.root / REGISTRY_DIR / "unreviewed.txt").write_text("ignored?")
        self.assertTrue(any("unexpected route registry entry" in error for error in check(self.root)))

    def test_dynamic_router_registration_fails_closed(self):
        self.mutate(
            "crates/web/src/lib.rs",
            '.route("/catalog", get(catalog_http::catalog))',
            '.route(dynamic_path, get(catalog))',
        )
        self.assertTrue(any("dynamic or non-literal" in error
                            for error in check(self.root)))

    def test_stale_registry_is_detected(self):
        self.mutate(
            str(REGISTRY_DIR / "00-baseline.tsv"),
            "/\tGET\t/\tExact",
            "/phantom\tGET\t/\tExact",
        )
        self.assertTrue(any("stale RIL taxonomy" in error
                            for error in check(self.root)))


if __name__ == "__main__":
    unittest.main()
