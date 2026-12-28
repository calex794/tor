"""UI governance: source ownership and reviewed CSS delivery, not visual acceptance."""
from collections import Counter
from html.parser import HTMLParser
import json
from pathlib import Path
import re
import unittest
from urllib.parse import urlsplit

ROOT = Path(__file__).resolve().parents[2]
ASSETS = ROOT / "crates/web/assets"
TEMPLATES = ROOT / "crates/web/templates"
CONTRACT = ROOT / "docs/ui/inventory/stylesheet-owners.json"

# Mask comments and strings so their contents cannot be mistaken for rules.
# This is a narrow lexical check, not a complete CSS parser.
COMMENTS_OR_STRINGS = re.compile(
    r"/\*.*?\*/|\"(?:\\.|[^\"\\])*\"|'(?:\\.|[^'\\])*'", re.S
)
IMPORTANT = re.compile(r"!\s*important\b", re.I)
IMPORTANT_DECL = re.compile(
    r"(?<![\w-])([-\w]+)\s*:\s*([^;{}]*?)\s*!\s*important\b", re.I
)
INCLUDED_CSS = re.compile(r'include_str!\(\s*"[^"]*/([^"/]+\.css)"\s*\)')


def css_code(source):
    return COMMENTS_OR_STRINGS.sub(
        lambda m: " " if m[0].startswith("/*") else '"_"', source
    )


def important_declarations(code):
    return Counter(
        name.lower() + ":" + " ".join(value.split())
        for name, value in IMPORTANT_DECL.findall(code)
    )


class StylesheetLinks(HTMLParser):
    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.paths = []

    def handle_starttag(self, tag, attrs):
        if tag != "link":
            return
        attrs = dict(attrs)
        if "stylesheet" not in (attrs.get("rel") or "").lower().split():
            return
        href = attrs.get("href") or ""
        self.paths.append(urlsplit(href).path if href else "")


def stylesheet_paths(source):
    parser = StylesheetLinks()
    parser.feed(source)
    parser.close()
    return parser.paths


class UiCssDeliveryTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.contract = json.loads(CONTRACT.read_text(encoding="utf-8"))
        cls.bundles = cls.contract["bundles"]
        cls.allowed_routes = {b["route"] for b in cls.bundles}

    def test_every_css_source_has_one_reviewed_owner(self):
        members = [m for b in self.bundles for m in b["members"]]
        expected = Counter(m["file"] for m in members)
        actual = Counter(p.relative_to(ASSETS).as_posix()
                         for p in ASSETS.rglob("*.css") if p.is_file())
        self.assertEqual(len(self.allowed_routes), len(self.bundles))
        self.assertEqual(actual, expected)
        self.assertTrue(all(n == 1 for n in expected.values()))
        self.assertTrue(all(m["owner"].strip() for m in members))

    def test_runtime_css_members_and_order_match_contract(self):
        for bundle in self.bundles:
            with self.subTest(route=bundle["route"]):
                source = (ROOT / bundle["renderer"]).read_text(encoding="utf-8")
                self.assertEqual(
                    [m["file"] for m in bundle["members"]],
                    INCLUDED_CSS.findall(source),
                )
        # The two shared assets and the optional asset must stay routed.
        router = (ROOT / "crates/web/src/lib.rs").read_text(encoding="utf-8")
        optional = (ROOT / self.bundles[2]["renderer"]).read_text(encoding="utf-8")
        for route in sorted(self.allowed_routes):
            self.assertIn('"' + route + '"', router + optional)

    def test_no_hidden_imports_or_empty_blocks(self):
        for path in sorted(ASSETS.rglob("*.css")):
            with self.subTest(file=path.name):
                code = css_code(path.read_text(encoding="utf-8"))
                self.assertNotRegex(code, r"(?i)@import\b")
                self.assertNotRegex(code, r"\{\s*\}")

    def test_no_unreviewed_important_declaration(self):
        approved = self.contract["existing_important"]
        self.assertTrue(set(approved) <= {
            p.name for p in ASSETS.rglob("*.css")
        })
        for path in sorted(ASSETS.rglob("*.css")):
            with self.subTest(file=path.name):
                code = css_code(path.read_text(encoding="utf-8"))
                found = important_declarations(code)
                self.assertEqual(sum(found.values()), len(IMPORTANT.findall(code)))
                # Allow removal of old overrides but never silently add new ones.
                self.assertFalse(found - Counter(approved.get(path.name, [])),
                                 found - Counter(approved.get(path.name, [])))

    def test_shared_shells_link_each_stylesheet_once(self):
        expected = ["/assets/site.css", "/assets/site-ui.css"]
        for name in ("layout.html", "reader_layout.html"):
            with self.subTest(template=name):
                self.assertEqual(expected, stylesheet_paths(
                    (TEMPLATES / name).read_text(encoding="utf-8")
                ))
        for path in sorted(TEMPLATES.rglob("*.html")):
            with self.subTest(template=path.name):
                links = stylesheet_paths(path.read_text(encoding="utf-8"))
                self.assertEqual(len(links), len(set(links)))
                for link in links:
                    if link.startswith("/assets/") and link.endswith(".css"):
                        self.assertIn(link, self.allowed_routes)

    def test_lexical_checks_ignore_comments_and_quoted_text(self):
        code = css_code(r'/* @import ""; x { } !important */'
                        r'.x { content: "@import {} !important"; }')
        self.assertNotRegex(code, r"@import|\{\s*\}|!\s*important")
        code = css_code(".x { display: none ! important; }")
        self.assertEqual(Counter({"display:none": 1}),
                         important_declarations(code))
        self.assertEqual(1, len(IMPORTANT.findall(code)))

    def test_link_check_detects_duplicates_despite_cache_queries(self):
        links = stylesheet_paths(
            '<link href="/assets/site.css?v=1" rel="stylesheet">'
            '<LINK REL="stylesheet" HREF="/assets/site.css?v=2">'
        )
        self.assertEqual(["/assets/site.css", "/assets/site.css"], links)
        self.assertNotEqual(len(links), len(set(links)))


if __name__ == "__main__":
    unittest.main()
