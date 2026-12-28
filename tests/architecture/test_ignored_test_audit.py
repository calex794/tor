"""Identity matching must never promote ambiguous or failed fixture output."""
from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from ignored_test_audit import build_audit, category  # noqa: E402
from ignored_test_log import parse_log  # noqa: E402


def header(package, target="tests/shared.rs"):
    return f"     Running {target} (target/debug/build/{package}/aabb/out/test-aabb)\n"


def summary(passed=0, ignored=0):
    return (f"test result: ok. {passed} passed; 0 failed; {ignored} ignored; "
            "0 measured; 0 filtered out; finished in 0.00s\n")


def ignore(name, reason="requires disposable PostgreSQL tor_ci"):
    return f"test {name} ... ignored, {reason}\n"


def job(job_id, role, content):
    return {"job_id": job_id, "run_id": 100, "role": role, "source_sha": "a" * 40,
            "conclusion": "success", "content": content}


class IgnoredTestAuditTests(unittest.TestCase):
    def test_interleaved_cargo_and_libtest_streams(self):
        text = (header("tor-a") + ignore("first") + header("tor-b") + ignore("second")
                + summary(ignored=2) + ignore("first") + summary(ignored=1))
        report = parse_log(text)
        self.assertEqual(report["status"], "attributed")
        self.assertEqual([key for key, _ in report["ignored"]], [
            ("tor-a", "tests/shared.rs", "first"),
            ("tor-a", "tests/shared.rs", "second"),
            ("tor-b", "tests/shared.rs", "first"),
        ])

    def test_deduplicate_profiles_but_not_crates_or_targets(self):
        common = header("tor-a") + ignore("same") + summary(ignored=1)
        extra = header("tor-b") + ignore("same", "requires loopback MinIO") + summary(ignored=1)
        runtime = header("tor-b") + "test same ... ok\n" + summary(passed=1)
        wrong_target = header("tor-a", "tests/other.rs") + "test same ... ok\n" + summary(passed=1)
        report = build_audit("a" * 40, [
            job(1, "default", common), job(2, "s3", common + extra),
            job(3, "runtime", runtime + wrong_target),
        ])
        self.assertEqual(report["summary"]["unique_ignored"], 2)
        self.assertEqual(report["summary"]["common"], 1)
        self.assertEqual(report["summary"]["named_success_observed"], 1)
        self.assertEqual(report["tests"][0]["status"], "execution_not_attributed")
        self.assertEqual(report["tests"][1]["successful_runtime_jobs"], [3])

    def test_nested_or_incomplete_logs_do_not_fabricate_success(self):
        child = (header("tor-a") + "test child ... ok\n" + summary(passed=1)
                 + "test parent ... ok\n" + summary(passed=1))
        self.assertEqual(parse_log(child)["status"], "ambiguous_job")
        self.assertEqual(parse_log(child)["passed"], [])
        malformed = header("tor-a") + "test parent ... ok\n" + summary(passed=2)
        self.assertEqual(parse_log(malformed)["status"], "partial_job")
        self.assertEqual(parse_log(malformed)["passed"], [])

    def test_reject_duplicate_missing_failed_and_foreign_baselines(self):
        text = header("tor-a") + ignore("same") + summary(ignored=1)
        jobs = [job(1, "default", text), job(2, "s3", text), job(3, "runtime", "")]
        for invalid in (
            jobs[:1], jobs[:2], jobs + [jobs[0]],
            [jobs[0], {**jobs[1], "source_sha": "b" * 40}, jobs[2]],
            [jobs[0], jobs[1], {**jobs[2], "conclusion": "failure"}],
            [jobs[0], job(2, "s3", text + text), jobs[2]],
        ):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                build_audit("a" * 40, invalid)

    def test_reason_is_hint_not_permission(self):
        self.assertEqual(category("MANUAL only: private Yandex bucket"), "operator_manual_review")
        self.assertEqual(category("private child of the disposable PostgreSQL fixture"), "fixture_child_review")
        self.assertEqual(category("requires disposable PG18 and MinIO"), "postgres_storage")
        self.assertEqual(category(""), "other_review")

    def test_ansi_and_github_timestamp(self):
        text = header("tor-a") + ignore("same") + summary(ignored=1)
        decorated = "\n".join("2026-12-11T12:00:00.000Z \x1b[32m" + line + "\x1b[0m"
                              for line in text.splitlines())
        self.assertEqual(parse_log(decorated), parse_log(text))


if __name__ == "__main__":
    unittest.main()
