"""Tests for exact-source multiset accounting and isolation contract."""
import hashlib
import importlib.util
from pathlib import Path
import sys
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
TOOLS = ROOT / "tools/perf_static"
sys.path.insert(0, str(TOOLS))
try:
    spec = importlib.util.spec_from_file_location("delta_report", TOOLS / "delta_report.py")
    delta = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(delta)
    import merge_snapshot
finally:
    sys.path.remove(str(TOOLS))

PATH = "crates/test/src/main.rs"
MATCH = b'sqlx::query("SELECT 1")'


def row(data, start, rule="tor-sqlx-query-in-loop", length=None):
    end = start + (len(MATCH) if length is None else length)
    return {
        "ruleId": rule, "file": f"/src/{PATH}", "severity": "warning",
        "text": data[start:end].decode(),
        "range": {"byteOffset": {"start": start, "end": end}},
    }


class DeltaTests(unittest.TestCase):
    def test_line_shift_and_multiplicity(self):
        old = MATCH
        new = b"\n\n" + MATCH + b";\n" + MATCH
        before = delta.candidates([row(old, 0)], [], {PATH: old})
        after = delta.candidates(
            [row(new, 2), row(new, 2 + len(MATCH) + 2)], [], {PATH: new}
        )
        result = delta.compare(before, after)
        self.assertEqual((result["unchanged"], result["introduced"], result["removed"]), (1, 1, 0))
        self.assertEqual(result["introduced_locations"][0]["line"], 4)
        reverse = delta.compare(after, before)
        self.assertEqual((reverse["unchanged"], reverse["introduced"], reverse["removed"]), (1, 0, 1))

    def test_context_change_and_exact_bytes(self):
        before = delta.candidates([row(MATCH, 0)], [], {PATH: MATCH})
        header = row(MATCH, 0, "tor-for-iterator-sqlx")
        after = delta.candidates([row(MATCH, 0)], [header], {PATH: MATCH})
        result = delta.compare(before, after)
        self.assertEqual(result["introduced_by_category"], {"iterator_once_per_entry": 1})
        self.assertEqual(result["removed_by_category"], {"unclassified": 1})
        test_scope = row(MATCH, 0, "tor-test-module")
        test_result = delta.compare(before, delta.candidates(
            [row(MATCH, 0)], [test_scope], {PATH: MATCH}))
        self.assertEqual(test_result["introduced_by_category"], {"explicit_test": 1})
        changed = MATCH.replace(b"1", b"2")
        changed_result = delta.compare(before, delta.candidates(
            [row(changed, 0)], [], {PATH: changed}))
        self.assertEqual((changed_result["introduced"], changed_result["removed"]), (1, 1))
        with self.assertRaises(ValueError):
            delta.candidates([row(MATCH, 0)], [], {PATH: changed})

    def test_manifest_validation(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            source = root / "src"
            p = source / PATH
            p.parent.mkdir(parents=True)
            p.write_bytes(MATCH)
            manifest = root / "input.sha256"
            manifest.write_text(f"{hashlib.sha256(MATCH).hexdigest()}  {PATH}\n")
            self.assertEqual(delta.manifest(manifest, source), {PATH: MATCH})
            extra = p.with_name("extra.rs")
            extra.write_bytes(b"fn main() {}")
            with self.assertRaises(ValueError):
                delta.manifest(manifest, source)
            extra.unlink()
            p.write_bytes(b"changed")
            with self.assertRaises(ValueError):
                delta.manifest(manifest, source)


    def test_actual_merge_parent_with_stale_event_base_and_shallow_checkout(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            repo = root / "repo"
            repo.mkdir()

            def git(*args, cwd=repo, stdin=None):
                return subprocess.check_output(
                    ["git", "-c", "user.name=CI", "-c", "user.email=ci@example.invalid", *args],
                    cwd=cwd, input=stdin, text=True, stderr=subprocess.PIPE,
                ).strip()

            git("init", "-q")
            git("commit", "-q", "--allow-empty", "-m", "event base")
            event_base = git("rev-parse", "HEAD")
            tree = git("rev-parse", "HEAD^{tree}")
            actual = git("commit-tree", tree, "-p", event_base, stdin="advanced main\n")
            head = git("commit-tree", tree, "-p", event_base, stdin="PR head\n")
            scan = git("commit-tree", tree, "-p", actual, "-p", head, stdin="merge\n")
            git("branch", "merge-fixture", scan)
            shallow = root / "shallow"
            git("clone", "-q", "--depth", "2", "--branch", "merge-fixture",
                repo.as_uri(), str(shallow), cwd=root)

            self.assertEqual(merge_snapshot.resolve(scan, event_base, head, shallow), actual)
            self.assertEqual(merge_snapshot.resolve(scan, actual, head, shallow), actual)
            for args in ((scan, event_base, actual), (actual, event_base, head),
                         (scan, "invalid", head)):
                with self.subTest(args=args), self.assertRaises(ValueError):
                    merge_snapshot.resolve(*args, shallow)
            git("checkout", "-q", "--detach", head, cwd=shallow)
            with self.assertRaises(ValueError):
                merge_snapshot.resolve(head, event_base, head, shallow)

    def test_same_revision_pair_and_advisory_workflow(self):
        w = (ROOT / ".github/workflows/perf-static-pilot.yml").read_text()
        for value in ("fetch-depth: 2", "github.event.pull_request.base.sha",
                      "github.event.pull_request.head.sha", "merge_snapshot.py",
                      "merge-parent-evidence.txt", '>> "$GITHUB_ENV"',
                      'git rev-parse "$SCAN_SHA^1"', "'crates/**/src/**/*.rs'",
                      'snapshot "$BASE_SHA"', 'ast_scan ast-base',
                      'ast_scan ast-context-base', "base-input.sha256", "delta_report.py"):
            self.assertIn(value, w)
        self.assertNotIn("--fail-on", w)
        self.assertNotIn("pull_request_target:", w)
        self.assertNotIn("contents: write", w)


if __name__ == "__main__":
    unittest.main()
