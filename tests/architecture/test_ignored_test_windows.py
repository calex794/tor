"""Window discovery must not turn nested output into automatic CI evidence."""
from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from ignored_test_audit import build_audit  # noqa: E402
from ignored_test_windows import review_windows  # noqa: E402
from test_ignored_test_audit import header, ignore, job, summary  # noqa: E402


def clean(package="tor-a", name="first", target="tests/shared.rs"):
    return header(package, target) + "running 1 test\n" + f"test {name} ... ok\n" + summary(passed=1)


class IgnoredWindowTests(unittest.TestCase):
    def test_isolate_clean_neighbors(self):
        nested = (header("tor-b") + "running 1 test\nrunning 1 test\n"
                  + "test child ... ok\n" + summary(passed=1)
                  + "test parent ... ok\n" + summary(passed=1))
        self.assertEqual(review_windows(clean() + nested + clean("tor-c", "last")), [
            ("tor-a", "tests/shared.rs", "first"),
            ("tor-c", "tests/shared.rs", "last"),
        ])

    def test_reject_incomplete_duplicate_and_unordered(self):
        invalid = [
            header("tor-a") + "test first ... ok\n" + summary(passed=1),
            header("tor-a") + "running 2 tests\ntest first ... ok\n" + summary(passed=1),
            header("tor-a") + "running 2 tests\ntest first ... ok\ntest first ... ok\n" + summary(passed=2),
            header("tor-a") + "running 1 test\n" + summary(passed=1) + "test first ... ok\n",
            header("tor-a") + "running 1 test\ntest first ... partial log\n" + summary(passed=1),
            clean() + "running 1 test\ntest child ... ok\n" + summary(passed=1),
        ]
        for text in invalid:
            with self.subTest(text=text):
                self.assertEqual(review_windows(text), [])

    def test_non_harness_cargo_run_is_boundary(self):
        text = clean() + "     Running \x60target/debug/tor-migrate\x60\n" + "running 1 test\n"
        self.assertEqual(review_windows(text), [("tor-a", "tests/shared.rs", "first")])

    def test_candidate_remains_unresolved(self):
        base = header("tor-a") + ignore("first") + summary(ignored=1)
        nested = (header("tor-b") + "running 1 test\nrunning 1 test\n"
                  + "test child ... ok\n" + summary(passed=1) + summary(passed=1))
        report = build_audit("a" * 40, [
            job(1, "default", base), job(2, "s3", base),
            job(3, "runtime", clean() + nested),
        ])
        self.assertEqual(report["summary"]["named_success_observed"], 0)
        self.assertEqual(report["summary"]["review_candidate_count"], 1)
        self.assertEqual(report["tests"][0]["review_candidate_jobs"], [3])
        self.assertEqual(report["tests"][0]["status"], "execution_not_attributed")


if __name__ == "__main__":
    unittest.main()
