"""FUZZ-07: verify source filtering, denominators and replay corpus guards."""
import importlib.util
from pathlib import Path
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location("coverage_report", ROOT / "fuzz/tools/coverage_report.py")
MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)


def metrics(count=10, covered=7, branches=False):
    result = {key: {"count": count, "covered": covered} for key in ("functions", "regions", "lines")}
    if branches:
        result["branches"] = {"count": 0, "covered": 0}
    return result


class FuzzCoverageReportTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.source = "crates/a/src/lib.rs"
        self.other = "crates/b/src/lib.rs"
        for name in (self.source, self.other, "fuzz/src/lib.rs", "vendor/crates/a/src/lib.rs"):
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("fn example() {}")
        (self.root / "fuzz").mkdir(exist_ok=True)

    def exported(self, entries):
        return {"type": "llvm.coverage.json.export", "version": "2.0.1",
                "data": [{"files": [{"filename": name, "summary": data}
                                   for name, data in entries]}]}

    def test_exact_owned_path_filter_and_missing_scope(self):
        raw = self.exported([
            (str(self.root / self.source), metrics(branches=True)),
            ("fuzz/src/lib.rs", metrics()),
            ("vendor/crates/a/src/lib.rs", metrics()),
            ("/outside/crates/a/src/lib.rs", metrics()),
        ])
        result = MODULE.summarize(raw, [self.source, self.other], self.root)
        self.assertEqual(len(result["owned_files"]), 1)
        self.assertEqual(result["excluded_non_owned_files"], 3)
        self.assertEqual(result["scope_files_without_llvm_mapping"], [self.other])
        self.assertEqual(result["scope_totals"]["lines"], {"covered": 7, "count": 10, "percent": 70.0})
        self.assertIsNone(result["scope_totals"]["branches"]["percent"])

    def test_missing_and_duplicate_coverage_fail_closed(self):
        for entries in [[], [(self.source, metrics(10, 0))],
                        [(self.source, metrics()), ("../" + self.source, metrics())],
                        [(self.source, metrics(10, 11))]]:
            with self.subTest(entries=entries), self.assertRaises(ValueError):
                MODULE.summarize(self.exported(entries), [self.source], self.root)

    def test_absent_branches_and_file_sum_not_union(self):
        result = MODULE.summarize(self.exported([
            (self.source, metrics()), (self.other, metrics(20, 10, branches=True)),
        ]), [self.source], self.root)
        self.assertEqual(result["linked_tor_totals"]["lines"]["count"], 30)
        self.assertEqual(result["scope_totals"]["lines"]["count"], 10)
        self.assertIsNone(result["linked_tor_totals"]["branches"])

    def test_lcov_excludes_harness_dependencies_and_normalizes(self):
        data = (f"SF:{self.root / self.source}\nDA:1,1\nend_of_record\n"
                "SF:fuzz/src/lib.rs\nDA:1,1\nend_of_record\n"
                "SF:/outside/crates/a/src/lib.rs\nDA:1,1\nend_of_record\n")
        self.assertEqual(MODULE.filter_lcov(data, self.root),
                         f"SF:{self.source}\nDA:1,1\nend_of_record\n")
        with self.assertRaises(ValueError):
            MODULE.filter_lcov("SF:/outside/x.rs\nend_of_record\n", self.root)

    def test_corpus_hashes_and_rejects_nonregular_or_oversized(self):
        directory = self.root / "corpus"
        directory.mkdir()
        (directory / "seed-000").write_bytes(b"synthetic")
        info = MODULE.corpus_info(directory, 16_384)
        self.assertEqual(info["files"], 1)
        self.assertEqual(info["bytes"], 9)
        self.assertRegex(info["inputs"][0]["sha256"], r"^[0-9a-f]{64}$")
        (directory / "seed-001").write_bytes(b"x" * 16_385)
        with self.assertRaises(ValueError):
            MODULE.corpus_info(directory, 16_384)
        (directory / "seed-001").unlink()
        (directory / "seed-001").symlink_to(directory / "seed-000")
        with self.assertRaises(ValueError):
            MODULE.corpus_info(directory, 16_384)

    def test_same_run_workflow_and_pinned_llvm(self):
        workflow = (ROOT / ".github/workflows/tor-rust-fuzz.yml").read_text()
        for marker in ("needs: fuzz", "actions/download-artifact@v4",
                       "name: tor-rust-fuzz-", "llvm-tools-preview",
                       "fuzz/tools/coverage_report.py", "tor-rust-coverage-",
                       "CARGO_NET_OFFLINE: 'true'", "timeout-minutes: 45"):
            self.assertIn(marker, workflow)
        self.assertNotIn("continue-on-error", workflow)


if __name__ == "__main__":
    unittest.main()
