"""RUST-MODERN-03C: preserve the exact security-sensitive SMTP probe contract."""
from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
from check_ril_governance import _mail_probe_guard  # noqa: E402


class MailProbeScopeTests(unittest.TestCase):
    def test_exact_probe_and_error_propagation(self):
        source = (ROOT / "crates/web/src/auth/admin_mail_cost/profile.rs").read_text(
            encoding="utf-8"
        )
        self.assertTrue(_mail_probe_guard(source))
        for before, after in (
            (".probe(&credentials)", ".skip_probe(&credentials)"),
            (".map_err(|_| StatusCode::BAD_GATEWAY)?;", ".ok();"),
            (".map_err(|_| StatusCode::BAD_GATEWAY)?;",
             ".map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;"),
        ):
            with self.subTest(before=before, after=after):
                self.assertEqual(source.count(before), 1)
                self.assertFalse(_mail_probe_guard(source.replace(before, after, 1)))


if __name__ == "__main__":
    unittest.main()
