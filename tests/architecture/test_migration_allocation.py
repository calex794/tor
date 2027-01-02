"""Migration allocation exercises real disposable Git histories, never a database."""
from contextlib import redirect_stderr, redirect_stdout
import csv
import hashlib
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from allocate_migrations import main, next_provisional, verify_retained_histories, verify_remote_main
from check_frozen_migrations import migration_tree
from migration_allocation import (
    AllocationError, allocate, check_append_only, create_allocation_commit, make_plan,
)

A = "migrations/202999221186_first.sql"
B = "migrations/202999221187_second.sql"
X = "migrations/202999221187_new_feature.sql"
Y = "migrations/202999221188_followup.sql"
NX = "migrations/202999221188_new_feature.sql"
NY = "migrations/202999221189_followup.sql"


class AllocationTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.repo = self.root / "work"
        self.repo.mkdir()
        self.git("init", "-q", "--initial-branch=main")
        self.git("config", "user.name", "TOR test")
        self.git("config", "user.email", "test@example.invalid")
        self.write(A, "SELECT 1;\n")
        self.write(B, "SELECT 2;\n")
        self.write("accepted.txt", "Published: 202999221187\n")
        self.base = self.commit()
        self.remote = self.root / "origin.git"
        subprocess.run(["git", "init", "-q", "--bare", "--initial-branch=main", str(self.remote)],
                       check=True, capture_output=True)
        self.git("remote", "add", "origin", str(self.remote))
        self.git("push", "-q", "-u", "origin", "main")
        self.git("checkout", "-qb", "feature")

    def git(self, *args):
        return subprocess.check_output(
            ["git", "-C", str(self.repo), *args], stderr=subprocess.STDOUT
        ).decode().strip()

    def write(self, path, text):
        target = self.repo / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text, encoding="utf-8")

    def commit(self):
        self.git("add", "-A")
        self.git("-c", "commit.gpgsign=false", "commit", "-qm", "fixture")
        return self.git("rev-parse", "HEAD")

    def collision(self, references=None):
        self.write(X, "SELECT 3;\n")
        self.write(Y, "SELECT 4;\n")
        if references is not None:
            self.write("tests/new.rs", references)
        return self.commit()

    def plan(self, head="HEAD", dependencies=()):
        return make_plan(self.repo, self.base, head, dependencies)

    def cli(self, *args):
        stdout, stderr = io.StringIO(), io.StringIO()
        with redirect_stdout(stdout), redirect_stderr(stderr):
            code = main([*args, "--repo", str(self.repo), "--base-ref", self.base])
        return code, stdout.getvalue(), stderr.getvalue()

    def history(self, *, drift=False, unknown=False, failed=False):
        target = self.root / "private.csv"
        with target.open("w", newline="", encoding="utf-8") as file:
            writer = csv.writer(file)
            writer.writerow(["database_name", "version", "description", "checksum_sha384_hex", "success"])
            for index, path in enumerate([A, B], 1):
                checksum = hashlib.sha384(f"SELECT {index};\n".encode()).hexdigest()
                writer.writerow(["tor_private", Path(path).name[:12],
                                 Path(path).stem[13:].replace("_", " "),
                                 "0" * 96 if drift and index == 2 else checksum,
                                 "f" if failed and index == 2 else "t"])
            if unknown:
                writer.writerow(["tor_private", "202999221190", "unknown", "1" * 96, "t"])
        target.chmod(0o600)
        return target

    def test_next_uses_base_and_untracked_local_files_without_writing(self):
        self.write("migrations/202999221200_untracked.sql", "SELECT 10;\n")
        status = self.git("status", "--porcelain")
        self.assertEqual(next_provisional(self.repo, self.base, "new_books"),
                         "migrations/202999221201_new_books.sql")
        self.assertEqual(status, self.git("status", "--porcelain"))
        self.assertFalse((self.repo / "migrations/202999221201_new_books.sql").exists())
        with self.assertRaisesRegex(AllocationError, "slug"):
            next_provisional(self.repo, self.base, "../unsafe")

    def test_exact_blob_preserving_commit_with_collision_and_non_cascading_references(self):
        head = self.collision(f'let first = "{X}";\nlet next = 202999221188;\n')
        report, edits = self.plan()
        self.assertEqual(self.plan()[0], report)
        self.assertEqual([(r["old"], r["new"]) for r in report["migrations"]],
                         [(X, NX), (Y, NY)])
        self.assertIn(NX.encode(), edits["tests/new.rs"].data)
        self.assertIn(b"let next = 202999221189;", edits["tests/new.rs"].data)
        final = create_allocation_commit(self.repo, report, edits)
        self.assertEqual(check_append_only(self.repo, self.base, final), (2, 2))
        source = migration_tree(self.repo, head, allow_provisional_collisions=True)
        result = migration_tree(self.repo, final)
        self.assertEqual(result, {A: source[A], B: source[B], NX: source[X], NY: source[Y]})
        self.assertEqual(self.git("show", final + ":accepted.txt"), "Published: 202999221187")
        self.assertEqual(self.git("rev-parse", final + "^"), head)
        self.assertEqual(self.git("rev-parse", "HEAD"), head)
        self.assertEqual(self.git("status", "--porcelain"), "")
        self.assertTrue((self.repo / X).is_file())
        self.assertTrue((self.repo / Y).is_file())

    def test_ambiguous_bare_collision_requires_review(self):
        self.collision("let version = 202999221187;\n")
        with self.assertRaisesRegex(AllocationError, "Ambiguous bare version"):
            self.plan()

    def test_sql_payload_references_never_rewritten(self):
        self.write(X, "SELECT 202999221187;\n")
        self.commit()
        with self.assertRaisesRegex(AllocationError, "manual review"):
            self.plan()

    def test_frozen_sql_changes_fail(self):
        self.write(B, "SELECT 999;\n")
        self.commit()
        with self.assertRaisesRegex(AllocationError, "Published migration"):
            self.plan()

    def test_frozen_sql_removed_fails(self):
        (self.repo / B).unlink()
        self.commit()
        with self.assertRaisesRegex(AllocationError, "Published migration"):
            self.plan()

    def test_duplicate_payload_fails(self):
        self.write(X, "SELECT 2;\n")
        self.commit()
        with self.assertRaisesRegex(AllocationError, "Identical SQL blobs"):
            self.plan()

    def test_provisional_order_and_dependency_fences(self):
        self.collision()
        report, _ = self.plan(dependencies=[(Y, X), (X, B)])
        self.assertEqual([r["new"] for r in report["migrations"]], [NX, NY])
        with self.assertRaisesRegex(AllocationError, "violates"):
            self.plan(dependencies=[(X, Y)])
        with self.assertRaisesRegex(AllocationError, "existing prerequisite"):
            self.plan(dependencies=[(Y, "migrations/missing.sql")])

    def test_two_pending_same_version_requires_order(self):
        self.write(X, "SELECT 3;\n")
        self.write("migrations/202999221187_other.sql", "SELECT 4;\n")
        self.commit()
        with self.assertRaisesRegex(AllocationError, "share a provisional version"):
            self.plan()

    def test_append_gate_rejects_unique_but_older_version(self):
        self.write("migrations/202999221100_late.sql", "SELECT 3;\n")
        self.commit()
        with self.assertRaisesRegex(AllocationError, "append"):
            check_append_only(self.repo, self.base, "HEAD")
        report, _ = self.plan()
        self.assertEqual(report["migrations"][0]["new"], "migrations/202999221188_late.sql")

    def test_already_allocated_commit_is_noop(self):
        self.write(NX, "SELECT 3;\n")
        head = self.commit()
        report, edits = self.plan()
        self.assertEqual(report["migrations"][0]["new"], NX)
        self.assertEqual(create_allocation_commit(self.repo, report, edits), head)

    def test_no_pending_and_version_limit(self):
        self.assertEqual(check_append_only(self.repo, self.base, "HEAD"), (2, 0))
        with self.assertRaisesRegex(AllocationError, "exhausted"):
            allocate({"migrations/999999999999_max.sql": "x"}, {X: "y"})

    def test_remote_main_advance_fences_old_plan(self):
        self.collision()
        verify_remote_main(self.repo, self.base)
        self.git("push", "-q", "origin", "HEAD:main")
        with self.assertRaisesRegex(AllocationError, "Remote main advanced"):
            verify_remote_main(self.repo, self.base)

    def test_commit_requires_exact_plan_and_private_history(self):
        head = self.collision()
        digest = self.plan()[0]["plan_sha256"]
        self.assertEqual(self.cli("commit", "--accept-plan", "wrong")[0], 2)
        self.assertEqual(self.cli("commit", "--accept-plan", digest)[0], 2)
        history = self.history()
        code, stdout, stderr = self.cli("commit", "--accept-plan", digest,
                                        "--history-csv", str(history),
                                        "--confirm-all-retained-histories")
        self.assertEqual(code, 0, stderr)
        result = json.loads(stdout)
        self.assertEqual(result["parent"], head)
        self.assertEqual(self.git("rev-parse", "HEAD"), head)
        self.assertNotIn("tor_private", stdout)
        self.assertEqual(check_append_only(self.repo, self.base, result["commit"]), (2, 2))
        self.write("unrelated.txt", "parallel change\n")
        self.commit()
        self.assertEqual(self.cli("commit", "--accept-plan", digest)[0], 2)

    def test_history_unknown_failed_or_changed_checksums_block(self):
        for case in [{"drift": True}, {"unknown": True}, {"failed": True}]:
            with self.subTest(case=case):
                with self.assertRaisesRegex(AllocationError, "private audit required"):
                    verify_retained_histories(self.repo, self.base, [self.history(**case)])
        history = self.history()
        history.chmod(0o644)
        with self.assertRaisesRegex(AllocationError, "private operator-owned"):
            verify_retained_histories(self.repo, self.base, [history])

    def test_history_inside_checkout_and_symlink_are_rejected(self):
        history = self.history()
        link = self.root / "linked.csv"
        link.symlink_to(history)
        with self.assertRaisesRegex(AllocationError, "outside the checkout"):
            verify_retained_histories(self.repo, self.base, [link])
        path = self.repo / "private.csv"
        path.write_bytes(history.read_bytes())
        path.chmod(0o600)
        with self.assertRaisesRegex(AllocationError, "outside the checkout"):
            verify_retained_histories(self.repo, self.base, [path])


if __name__ == "__main__":
    unittest.main()
