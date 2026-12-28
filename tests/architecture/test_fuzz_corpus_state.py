"""FUZZ-08: validation, exact line preservation and trusted cache boundaries."""
import json
from pathlib import Path
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "fuzz/tools"))

from corpus_state import (identity, inventory, restore, validate_snapshot,
                          preserves_coverage, SCHEMA)  # noqa: E402


class FuzzCorpusStateTests(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.root = Path(work.name)
        self.config = {"schema": SCHEMA, "targets": {"a": "a-v1"},
                       "engine": {"name": "libFuzzer"}, "max_input_bytes": 16,
                       "lock_sha256": "a" * 64}
        self.snapshot = self.root / "snapshot"
        self.corpus = self.snapshot / "corpus" / "a"
        self.corpus.mkdir(parents=True)
        (self.corpus / "seed-000").write_bytes(b"seed")
        (self.corpus / ("a" * 40)).write_bytes(b"mutated")
        self.manifest = self.snapshot / "manifest.json"
        self.manifest.write_text(json.dumps({
            "configuration": self.config, "compatibility": identity(self.config),
            "source_sha": "b" * 40, "selection": {"a": "minimized"},
            "inventory": inventory(self.snapshot / "corpus", self.config, saved=True),
        }))
        self.destination = self.root / "new"
        (self.destination / "a").mkdir(parents=True)
        (self.destination / "a" / "seed-000").write_bytes(b"seed")

    def test_roundtrip_preserves_seeds_and_deduplicates(self):
        validate_snapshot(self.snapshot, self.config)
        restore(self.snapshot, self.destination, self.config)
        restore(self.snapshot, self.destination, self.config)
        self.assertEqual(len(list((self.destination / "a").iterdir())), 2)

    def test_tampering_incompatible_schema_and_collision_fail(self):
        incompatible = {**self.config, "max_input_bytes": 17}
        with self.assertRaises(ValueError):
            validate_snapshot(self.snapshot, incompatible)
        (self.destination / "a" / "seed-000").write_bytes(b"other")
        with self.assertRaises(ValueError):
            restore(self.snapshot, self.destination, self.config)
        self.assertEqual(len(list((self.destination / "a").iterdir())), 1)
        (self.corpus / ("a" * 40)).write_bytes(b"tamper")
        with self.assertRaises(ValueError):
            validate_snapshot(self.snapshot, self.config)

    def test_cache_miss_is_seed_only(self):
        restore(self.root / "missing", self.destination, self.config)
        self.assertEqual(len(list((self.destination / "a").iterdir())), 1)

    def test_equal_counts_cannot_hide_lost_line(self):
        before, after = self.root / "before.lcov", self.root / "after.lcov"
        before.write_text("SF:crates/a/src/lib.rs\nDA:1,1\nDA:2,1\nend_of_record\n")
        after.write_text("SF:crates/a/src/lib.rs\nDA:1,1\nDA:3,1\nend_of_record\n")
        row = {"owned_files": [{"path": "crates/a/src/lib.rs", "metrics": {
            "lines": {"count": 3, "covered": 2},
            "regions": {"count": 3, "covered": 2},
        }}]}
        self.assertFalse(preserves_coverage(row, row, before, after))
        after.write_text(before.read_text())
        self.assertTrue(preserves_coverage(row, row, before, after))

    def test_cache_write_is_main_only_and_after_verification(self):
        workflow = (ROOT / ".github/workflows/tor-rust-fuzz.yml").read_text()
        self.assertEqual(workflow.count("uses: actions/cache/save@v4"), 1)
        start = workflow.index("- name: Save verified corpus only from trusted main")
        step = workflow[start:workflow.index("- name: Retain verified corpus snapshot", start)]
        self.assertIn("github.ref == 'refs/heads/main'", step)
        self.assertIn("github.event_name == 'push'", step)
        self.assertIn("github.event_name == 'workflow_dispatch'", step)
        self.assertLess(workflow.index("corpus_state.py snapshot"), start)
        self.assertIn("uses: actions/cache/restore@v4", workflow)
        self.assertNotIn("pull_request_target", workflow)


if __name__ == "__main__":
    unittest.main()
