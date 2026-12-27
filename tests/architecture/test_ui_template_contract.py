"""UI-02: static HTML template contracts, not rendered DOM acceptance."""
from collections import Counter
from html.parser import HTMLParser
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[2] / "crates/web/templates"
SCRIPTS = {
    "layout.html": ["/assets/appearance.js"],
    "reader_layout.html": ["/assets/appearance.js"],
    "auth_dialog.html": ["/assets/auth-dialog.js"],
    "author_cover_settings.html": ["/assets/cover-picker.js"],
    "author_import_chapters.html": ["/assets/chapter-import.js"],
    "author_new_book.html": ["/assets/book-title-suggestions.js"],
    "reader.html": ["/assets/free-reader.js", "/assets/free-s3-reader.js"],
}
STYLES = {"operator_overview.html": 1, "operator_traces.html": 1}


class TemplateAudit(HTMLParser):
    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.tags = Counter()
        self.ids = Counter()
        self.scripts = []
        self.language = None
        self.targets = []
        self.first_control = None
        self.errors = []
        self.in_script = False

    def handle_starttag(self, tag, attrs):
        self.tags[tag] += 1
        names = Counter(key for key, _ in attrs)
        if any(n > 1 for n in names.values()):
            self.errors.append(f"duplicate attribute on {tag}")
        attr = dict(attrs)
        if tag == "html":
            self.language = attr.get("lang")
        if self.first_control is None and (tag in {"button", "input", "select", "textarea"}
                                           or tag == "a" and "href" in attr):
            self.first_control = (tag, attr.get("href"))
        for key in ("aria-controls", "aria-labelledby", "aria-describedby"):
            self.targets.extend((attr.get(key) or "").split())
        if tag == "label" and attr.get("for"):
            self.targets.append(attr["for"])
        if any(key.startswith("on") for key in attr):
            self.errors.append(f"inline event attribute on {tag}")
        identifier = attr.get("id")
        # A template substitution is not a literal ID. The rendered DOM
        # must still be checked in authenticated browser fixtures.
        if identifier and "<!--" not in identifier:
            self.ids[identifier] += 1
        if tag == "script":
            src = (attr.get("src") or "").split("?", 1)[0]
            self.scripts.append(src)
            if not src.startswith("/assets/") or src.startswith("//"):
                self.errors.append("unreviewed or inline script")
            self.in_script = True

    def handle_endtag(self, tag):
        if tag == "script":
            self.in_script = False

    def handle_data(self, data):
        if self.in_script and data.strip():
            self.errors.append("literal script body")


def inspect(source):
    parser = TemplateAudit()
    parser.feed(source)
    parser.close()
    return parser


class UiTemplateTests(unittest.TestCase):
    def test_all_templates_have_reviewed_script_and_style_owners(self):
        names = set()
        for path in sorted(ROOT.rglob("*.html")):
            name = path.relative_to(ROOT).as_posix()
            names.add(name)
            with self.subTest(template=name):
                audit = inspect(path.read_text(encoding="utf-8"))
                self.assertEqual([], audit.errors)
                self.assertEqual(SCRIPTS.get(name, []), audit.scripts)
                self.assertEqual(STYLES.get(name, 0), audit.tags["style"])
                self.assertFalse([key for key, n in audit.ids.items() if n > 1])
        self.assertTrue(set(SCRIPTS) | set(STYLES) <= names)

    def test_shared_shells_have_one_document_and_main(self):
        for name in ("layout.html", "reader_layout.html"):
            audit = inspect((ROOT / name).read_text(encoding="utf-8"))
            with self.subTest(template=name):
                for tag in ("html", "head", "body", "main", "title"):
                    self.assertEqual(1, audit.tags[tag], tag)
                self.assertEqual(1, audit.ids["main"])
                self.assertEqual("ru", audit.language)
                self.assertEqual(("a", "#main"), audit.first_control)
                self.assertFalse(set(audit.targets) - set(audit.ids))

    def test_real_ids_are_distinct_from_data_attributes(self):
        audit = inspect('<div id="a" data-id="a"></div><p data-id="a"></p>')
        self.assertEqual({"a": 1}, audit.ids)
        self.assertEqual([], audit.errors)
        self.assertEqual(2, inspect('<div id="a"></div><p id="a"></p>').ids["a"])

    def test_inline_script_event_and_duplicate_attribute_are_detected(self):
        audit = inspect('<script>run()</script><a href="/" href="/x" onclick="run()">x</a>')
        self.assertIn("unreviewed or inline script", audit.errors)
        self.assertIn("literal script body", audit.errors)
        self.assertIn("duplicate attribute on a", audit.errors)
        self.assertIn("inline event attribute on a", audit.errors)


if __name__ == "__main__":
    unittest.main()
