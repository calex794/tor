"""Guard literal forms in both the HTML templates and Rust page builders."""
import re
import unittest
from pathlib import Path

WEB = Path(__file__).resolve().parents[2] / "crates/web"
PASSWORD = re.compile(r"""\btype\s*=\s*["']?password\b""", re.I)


def password_forms(source):
    source = source.replace(r'\"', '"').replace("\\\n", "")
    for form in re.findall(r"<form\b(?:(?!<form\b).)*?</form>", source, re.I | re.S):
        if PASSWORD.search(form):
            yield form


class SecretForms(unittest.TestCase):
    def assert_protected(self, form):
        tag = form.split(">", 1)[0]
        self.assertRegex(tag, r'(?i)\smethod="post"')
        self.assertRegex(tag, r'\saction="/[^/"]')
        self.assertNotRegex(form, r"(?i)\sform(method|action)\s*=")
        self.assertRegex(form, r'<input\b(?=[^>]* type="hidden")(?=[^>]* name="csrf_token")')

    def test_password_forms(self):
        for folder, pattern, minimum in [("templates", "*.html", 4), ("src", "*.rs", 12)]:
            count = 0
            for path in (WEB / folder).rglob(pattern):
                for form in password_forms(path.read_text(encoding="utf-8")):
                    with self.subTest(path=path, index=count):
                        self.assert_protected(form)
                    count += 1
            self.assertGreaterEqual(count, minimum, "review removed or dynamically split forms")

    def test_book_password_required_only_for_transfer(self):
        source = (WEB / "src/auth/book_ownership_finance.rs").read_text(encoding="utf-8")
        forms = re.findall(r"<form\b.*?</form>", source, re.I | re.S)
        for action in ("shares", "transfer"):
            matches = [f for f in forms if f'/settings/ownership/{action}"' in f]
            self.assertEqual(len(matches), 1)
            form = matches[0]
            self.assert_protected(form)
            self.assertEqual(len(PASSWORD.findall(form)), int(action == "transfer"))
            if action == "transfer":
                self.assertRegex(form, r'<input\b(?=[^>]* type="password")(?=[^>]* required)')

    def test_reject_implicit_get_override_and_missing_csrf(self):
        good = ('<form action="/login" method="post"><input type="password">'
                '<input type="hidden" name="csrf_token"><button>OK</button></form>')
        self.assert_protected(good)
        for bad in [good.replace('method="post"', ''), good.replace('post', 'get'),
                    good.replace('<button', '<button formmethod="get"'),
                    good.replace('csrf_token', 'other')]:
            with self.assertRaises(AssertionError):
                self.assert_protected(bad)
