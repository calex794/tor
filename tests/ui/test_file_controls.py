"""UI-FILE-CONTROLS-01: no unstyled literal file input in production web markup."""
import re
import unittest
from html.parser import HTMLParser
from pathlib import Path


ROOT = Path(__file__).resolve().parents[2] / "crates" / "web"
INPUT = re.compile(r"""<input\b(?:[^"'<>]|"[^"]*"|'[^']*')*>""", re.IGNORECASE | re.DOTALL)


class InputParser(HTMLParser):
    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.unstyled = False

    def handle_starttag(self, tag, attrs):
        if tag != "input":
            return
        attrs = dict(attrs)
        if (attrs.get("type") or "").lower() == "file":
            self.unstyled = "ui-file-input" not in (attrs.get("class") or "").split()

    def handle_startendtag(self, tag, attrs):
        self.handle_starttag(tag, attrs)


def violations(source):
    # Normalize escaped Rust/JS string quotes before identifying complete tags.
    source = source.replace('\\"', '"').replace("\\'", "'")
    for match in INPUT.finditer(source):
        parser = InputParser()
        parser.feed(match.group())
        if parser.unstyled:
            yield source.count("\n", 0, match.start()) + 1


class FileControlContract(unittest.TestCase):
    def test_detects_native_controls(self):
        for markup in (
            '<input type="file">',
            "<input class='other' type='file' />",
            '<input TYPE=FILE>',
            '<input title="a > b" type="file">',
            '<input\n type="file" class="ui-file-input-other">',
            r'<input id=\"cover\" type=\"file\">',
        ):
            with self.subTest(markup=markup):
                self.assertEqual(list(violations(markup)), [1])

    def test_accepts_shared_control_and_non_files(self):
        for markup in (
            '<input class="other ui-file-input" type="file">',
            r'<input class=\"ui-file-input\" type=\"file\">',
            '<input type="text">',
            'input[type="file"]',
        ):
            with self.subTest(markup=markup):
                self.assertEqual(list(violations(markup)), [])

    def test_production_markup(self):
        found = []
        for directory in ("templates", "src", "assets"):
            for path in sorted((ROOT / directory).rglob("*")):
                if path.suffix not in {".html", ".rs", ".js", ".mjs", ".cjs"}:
                    continue
                if "tests" in path.relative_to(ROOT).parts or path.stem == "tests" or path.stem.endswith("_test"):
                    continue
                if not path.is_file():
                    continue
                source = path.read_text(encoding="utf-8")
                found.extend(f"{path.relative_to(ROOT)}:{line}" for line in violations(source))
        self.assertFalse(found, "Unstyled file input(s):\n" + "\n".join(found))


if __name__ == "__main__":
    unittest.main()
