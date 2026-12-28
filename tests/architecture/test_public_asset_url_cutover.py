"""ASSETS-01: require current public URLs in routes, modules and browser fixtures."""
import json
from pathlib import Path
import re
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
from generate_edge_routes import GENERATED, public_pairs, route_pairs

MAPPING = ROOT / "docs/contracts/public-asset-url-cutover.json"


class PublicAssetUrlCutover(unittest.TestCase):
    def test_exact_reviewed_resource_routes(self):
        mapping = json.loads(MAPPING.read_text(encoding="utf-8"))
        self.assertEqual(len(mapping), 18)
        self.assertEqual(len(set(mapping.values())), 18)
        pairs = public_pairs(route_pairs(ROOT))
        text = (ROOT / GENERATED).read_text(encoding="utf-8")
        route_map = text.split('map "$request_method:$uri" $tor_edge_route_allowed {', 1)[1]
        patterns = [re.compile(line.strip()[1:-3]) for line in
                    route_map.split("\n}", 1)[0].splitlines()
                    if line.strip().startswith("~^")]
        for old, new in mapping.items():
            self.assertNotIn(("GET", old), pairs)
            self.assertIn(("GET", new), pairs)
            self.assertNotRegex(new, r"(?:newboo|tor-)")
            self.assertFalse(any(p.fullmatch("GET:" + old) for p in patterns))
            self.assertTrue(any(p.fullmatch("GET:" + new) for p in patterns))
            self.assertTrue(any(p.fullmatch("HEAD:" + new) for p in patterns))

    def test_runtime_does_not_reference_old_public_url_literals(self):
        mapping = json.loads(MAPPING.read_text(encoding="utf-8"))
        # Exclude Rust #[cfg(test)] tails. Relative include_str! paths such as
        # ../assets/newboo-... and private source names are not HTTP URLs.
        boundary = r"(?:(?<![A-Za-z0-9_./-])|(?<=https://pandaolate.ru)|(?<=http://pandaolate.ru))"
        extensions = {".rs", ".html", ".js", ".mjs", ".css"}
        roots = (ROOT / "crates/web/src", ROOT / "crates/web/templates",
                 ROOT / "crates/web/assets")
        leftovers = []
        for root in roots:
            for path in sorted(root.rglob("*")):
                if not path.is_file() or path.suffix not in extensions:
                    continue
                text = path.read_text(encoding="utf-8").split("#[cfg(test)]", 1)[0]
                for old in mapping:
                    if re.search(boundary + re.escape(old) + r"(?![A-Za-z0-9_.-])", text):
                        leftovers.append((path.relative_to(ROOT).as_posix(), old))
        self.assertEqual(leftovers, [])

    def test_paid_module_imports_resolve_both_locally_and_over_http(self):
        assets = ROOT / "crates/web/assets"
        module = (assets / "newboo-paid-reader.mjs").read_text(encoding="utf-8")
        relatives = re.findall(r"""from\s+["']\./([^"']+)["']""", module)
        self.assertIn("paid-comments.mjs", relatives)
        registered = public_pairs(route_pairs(ROOT))
        for name in relatives:
            self.assertTrue((assets / name).is_file())
            self.assertIn(("GET", "/assets/" + name), registered)

    def test_browser_fixtures_request_current_paths(self):
        roots = (ROOT / "tests/load", ROOT / "tools")
        for root in roots:
            for path in root.rglob("*.cjs"):
                text = path.read_text(encoding="utf-8")
                self.assertNotRegex(text, r"(?<![.\w])/assets/(?:newboo[.-]|tor-)", str(path))
        delivery = (ROOT / "tests/load/flow_reading_session/delivery.cjs").read_text()
        registered = public_pairs(route_pairs(ROOT))
        for name in re.findall(r"^  \['([^']+)',", delivery, re.M):
            self.assertIn(("GET", "/assets/" + name), registered)

    def test_new_fallback_uses_only_unbranded_public_namespace(self):
        for name in ("nginx-http.conf", "nginx-server.conf",
                     "site/index.html", "site/game.js"):
            text = (ROOT / "ops/fallback" / name).read_text(encoding="utf-8")
            self.assertNotIn("/_tor-fallback/", text)
            self.assertIn("/_fallback/", text)


if __name__ == "__main__":
    unittest.main()
