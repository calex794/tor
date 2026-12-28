"""FUZZ-04B1: keep reviewed source anchors and remaining gaps explicit."""
import json
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[2]
MANIFEST = ROOT / "docs/contracts/fuzz-boundary-review-v1.json"
STATES = {"partial", "missing", "runtime_specific", "candidate"}


class FuzzBoundaryReviewTests(unittest.TestCase):
    def setUp(self):
        self.data = json.loads(MANIFEST.read_text(encoding="utf-8"))

    def test_scope_and_identity(self):
        self.assertEqual(self.data["schema"], "tor_fuzz_boundary_review_v1")
        self.assertRegex(self.data["reviewed_against"], r"^[0-9a-f]{40}$")
        self.assertIn("not the complete", self.data["scope"])
        self.assertTrue(self.data["unresolved"])
        rows = self.data["boundaries"]
        self.assertGreater(len(rows), 0)
        self.assertEqual(len(rows), len({row["id"] for row in rows}))

    def test_review_states_and_target_provenance(self):
        target_sets = self.data["target_evidence"]
        main = set(target_sets["main"])
        pending = set(target_sets["validated_on_unmerged_1743"])
        self.assertFalse(main & pending)
        for target in main:
            self.assertTrue((ROOT / "fuzz/fuzz_targets" / (target + ".rs")).is_file())
        for row in self.data["boundaries"]:
            with self.subTest(boundary=row["id"]):
                self.assertIn(row["review"], STATES)
                self.assertIn(row["priority"], {"P0", "P1"})
                self.assertTrue(row["origin"] and row["limits"] and row["remaining"] and row["next"])
                self.assertTrue(row["evidence"])
                self.assertEqual(len(row["targets"]), len(set(row["targets"])))
                self.assertLessEqual(set(row["targets"]), main | pending)
                self.assertEqual(bool(row["targets"]), row["review"] == "partial")

    def test_explicit_http_bindings_match_reviewed_ril(self):
        registry = json.loads((ROOT / "docs/contracts/ril-route-guards-v1.json").read_text(
            encoding="utf-8"
        ))["routes"]
        fields = ("method", "template", "source", "handler", "policy")
        identities = {tuple(row[field] for field in fields) for row in registry}
        mapped = set()
        for row in self.data["boundaries"]:
            bindings = row.get("http_bindings", [])
            if row["review"] == "candidate":
                self.assertFalse(bindings)
            for binding in bindings:
                identity = tuple(binding[field] for field in fields)
                with self.subTest(boundary=row["id"], binding=identity):
                    self.assertIn(identity, identities)
                    self.assertNotIn(identity, mapped)
                mapped.add(identity)
        self.assertTrue(mapped)
        print("FUZZ-04B2_HTTP_BINDINGS " + str(len(mapped)))

    def test_source_anchors_still_exist(self):
        cache = {}
        count = 0
        for row in self.data["boundaries"]:
            for item in row["evidence"]:
                relative = Path(item["path"])
                with self.subTest(boundary=row["id"], source=str(relative)):
                    self.assertFalse(relative.is_absolute())
                    self.assertNotIn("..", relative.parts)
                    path = ROOT / relative
                    self.assertTrue(path.is_file())
                    if path not in cache:
                        source = path.read_text(encoding="utf-8")
                        if path.suffix == ".rs":
                            source = source.split("#[cfg(test)]", 1)[0]
                        cache[path] = source
                    self.assertTrue(item["anchors"])
                    for anchor in item["anchors"]:
                        with self.subTest(anchor=anchor):
                            self.assertTrue(anchor.strip())
                            self.assertIn(anchor, cache[path], msg=f"stale source anchor: {anchor}")
                        count += 1
        print("FUZZ-04B1_SUMMARY " + json.dumps({
            "reviewed_families": len(self.data["boundaries"]),
            "source_files": len(cache),
            "source_anchors": count,
            "complete_coverage_claims": 0,
        }, sort_keys=True))


if __name__ == "__main__":
    unittest.main()
