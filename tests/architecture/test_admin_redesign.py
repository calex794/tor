"""ADMIN-REDESIGN: keep presentation scoped and the overview accessible.

These guards complement real HTTP/PostgreSQL and Chromium tests.
They are not visual acceptance or proof of authorization on their own.
"""
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[2]


class AdminRedesignTests(unittest.TestCase):
    def setUp(self):
        self.shell = (ROOT / "crates/web/src/pages/admin_shell.rs").read_text(
            encoding="utf-8"
        )
        self.nav = (ROOT / "crates/web/src/pages/admin_shell/nav.rs").read_text(
            encoding="utf-8"
        )
        self.css = (ROOT / "crates/web/assets/newboo-port.css").read_text(
            encoding="utf-8"
        )

    def test_overview_has_accessible_title_without_decorative_brand(self):
        self.assertIn('"/odmen",\n        "Обзор",', self.nav)
        self.assertIn('<h1 class="admin-dashboard-heading">Обзор</h1>', self.shell)
        self.assertNotIn('class="admin-shell__brand"', self.shell + self.nav)
        self.assertNotIn("Администрирование TOR</h1>", self.shell)
        self.assertNotIn("Обзор платформы и рабочие очереди.", self.shell)
        self.assertIn(".admin-dashboard-header .admin-dashboard-heading {", self.css)
        self.assertIn("clip:rect(0,0,0,0)", self.css)

    def test_navigation_has_native_sections_and_tabs(self):
        self.assertIn('class="admin-shell__section-link"', self.nav)
        self.assertIn('class="admin-shell__tabs"', self.nav)
        self.assertNotIn('class="admin-shell__nav-group"', self.nav)
        self.assertIn("let nav = navigation(active);", self.shell)
        self.assertIn("let tabs = tabs(active, counts);", self.shell)
        self.assertIn("{tabs}{content}", self.shell)
        self.assertIn("overflow-x:auto", self.css)
        self.assertIn("count.filter(|value| *value > 0)", self.nav)

    def test_build_metadata_stays_separate_and_server_rendered(self):
        self.assertIn(
            '{version}<div class="admin-dashboard-build-meta">{build_time}</div>',
            self.shell,
        )
        for marker in ("admin-release-version", "admin-build-time", "admin-build-age"):
            with self.subTest(marker=marker):
                self.assertIn(f'data-testid="{marker}"', self.shell)
        self.assertIn("data-build-age-seconds", self.shell)
        self.assertIn("Время сборки не определено", self.shell)
        self.assertIn(".admin-dashboard-build-meta { display:flex; flex-wrap:wrap;", self.css)

    def test_shared_presentation_has_no_storage_or_mutation_authority(self):
        self.assertNotIn("sqlx::", self.shell + self.nav)
        self.assertNotIn("PgPool", self.shell + self.nav)
        self.assertNotIn("std::env::", self.shell + self.nav)
        self.assertNotIn('method="post"', self.shell + self.nav)
        self.assertIn("if administrator {", self.shell)
        self.assertIn("super::layout(title, description, content)", self.shell)


if __name__ == "__main__":
    unittest.main()
