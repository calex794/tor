"""Admin alias: retain role enforcement and all existing /odmen/ ACLs."""
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[2]


class AdminAliasTests(unittest.TestCase):
    def test_entry_uses_ascii_path_and_admin_role(self):
        routes = (ROOT / "crates/web/src/auth.rs").read_text()
        module = (ROOT / "crates/web/src/auth/admin_entry.rs").read_text()
        account = (ROOT / "crates/web/src/auth/account_home.rs").read_text()
        self.assertIn('"/odmen", get(admin_entry::page)', routes)
        self.assertIn("state.accounts.session_actor(&digest).await", module)
        self.assertIn("if !verified.administrator", module)
        self.assertIn("StatusCode::NOT_FOUND", module)
        self.assertIn("noindex, nofollow", module)
        header = (ROOT / "crates/web/src/header_nav.rs").read_text()
        nav = (ROOT / "crates/web/src/pages/admin_shell/nav.rs").read_text(encoding="utf-8")
        sidebar = (ROOT / "crates/web/templates/account_nav.html").read_text()
        self.assertIn("if visitor.administrator", header)
        self.assertIn('class="site-account-menu__item" href="/odmen"', header)
        self.assertIn('class="site-mobile-nav__link" href="/odmen"', header)
        self.assertIn('("/odmen/audience", "Аудитория")', nav)
        self.assertNotIn('href=\\"/odmen', account)
        self.assertNotIn('href="/odmen', sidebar)

    def test_does_not_advertise_alias_as_role_security(self):
        doc = (ROOT / "docs/security/admin-odmen-alias.md").read_text()
        self.assertIn("NOT a security boundary", doc)
        self.assertIn("no longer registered", doc)
        self.assertIn("return 404", doc)
        self.assertIn("No old aliases", doc)


if __name__ == "__main__":
    unittest.main()
