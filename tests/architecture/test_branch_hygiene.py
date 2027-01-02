"""Branch cleanup is infrastructure-only; no production DB or credentials."""
import subprocess
import tempfile
import unittest
from pathlib import Path

from tools.branch_hygiene import Git, REPO, open_refs, plan, recheck, trusted_apply

A, B, M = "a" * 40, "b" * 40, "c" * 40


def branch(name, sha=A, protected=False):
    return {"name": name, "commit": {"sha": sha}, "protected": protected}


def pr(name, *, sha=A, base="main", state="closed", merged=True, repo=REPO, number=1):
    return {"number": number, "state": state, "merged_at": "2026-12-01" if merged else None,
            "merge_commit_sha": M if merged else None,
            "head": {"ref": name, "sha": sha, "repo": {"full_name": repo}},
            "base": {"ref": base, "repo": {"full_name": REPO}}}


class PlanTests(unittest.TestCase):
    def test_only_exact_direct_merged_branch_is_eligible(self):
        branches = [branch(n) for n in ("main", "merged", "stacked", "closed", "missing",
                                         "reused", "active", "base", "fork", "release/v1")]
        branches.append(branch("protected", protected=True))
        pulls = [pr("merged"), pr("stacked", base="other"), pr("closed", merged=False),
                 pr("reused", sha=B), pr("active"), pr("active", state="open", merged=False),
                 pr("base"), pr("fork-work", base="base", state="open", merged=False,
                                repo="other/fork"), pr("fork", repo="other/fork"),
                 pr("protected"), pr("release/v1")]
        candidates, held = plan(branches, pulls, lambda sha: sha == M)
        self.assertEqual([x["name"] for x in candidates], ["merged"])
        self.assertEqual({x["name"]: x["reason"] for x in held},
                         {"main": "protected_or_reserved", "stacked": "intermediate_merge",
                          "closed": "closed_unmerged", "missing": "no_matching_pr",
                          "reused": "head_changed", "active": "open_pr_head_or_base",
                          "base": "open_pr_head_or_base", "fork": "no_matching_pr",
                          "release/v1": "protected_or_reserved",
                          "protected": "protected_or_reserved"})

    def test_missing_merge_ancestry_is_not_eligible(self):
        candidates, held = plan([branch("merged")], [pr("merged")], lambda _: False)
        self.assertFalse(candidates)
        self.assertEqual(held[0]["reason"], "merge_not_proven_in_main")

    def test_protect_fork_pr_base_not_fork_head(self):
        self.assertEqual(open_refs([pr("same-name", base="internal", state="open",
                                      merged=False, repo="other/fork")]), {"internal"})

    def test_fresh_open_base_protection_and_ref_checks(self):
        names = ["ok", "base", "changed", "absent", "protected", "main"]
        batch = [{"name": n, "sha": A} for n in names]
        ready, skipped = recheck(batch, {"base"}, {"protected"},
                                 {"ok": A, "base": A, "changed": B, "protected": A, "main": A})
        self.assertEqual([x["name"] for x in ready], ["ok"])
        self.assertEqual([x["reason"] for x in skipped],
                         ["new_open_pr_head_or_base", "head_changed", "already_absent",
                          "protected_or_reserved", "protected_or_reserved"])

    def test_apply_requires_trusted_main_and_event(self):
        env = {"GITHUB_REPOSITORY": REPO, "GITHUB_REF": "refs/heads/main",
               "GITHUB_EVENT_NAME": "push"}
        self.assertTrue(trusted_apply(env))
        for key, value in (("GITHUB_REPOSITORY", "other/tor"), ("GITHUB_REF", "refs/heads/other"),
                           ("GITHUB_EVENT_NAME", "pull_request_target"),
                           ("GITHUB_EVENT_NAME", "pull_request")):
            self.assertFalse(trusted_apply({**env, key: value}))


class GitLeaseTests(unittest.TestCase):
    def test_atomic_delete_rejects_moved_head_and_preserves_entire_batch(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            remote, work = root / "remote.git", root / "work"
            subprocess.run(["git", "init", "--bare", "-q", str(remote)], check=True)
            subprocess.run(["git", "init", "-q", str(work)], check=True)
            git = Git(work)
            git.command("config", "user.name", "TOR test")
            git.command("config", "user.email", "test@example.invalid")
            git.command("remote", "add", "origin", str(remote))
            git.command("commit", "--allow-empty", "-m", "first")
            first = git.command("rev-parse", "HEAD").stdout.strip()
            git.command("push", "origin", "HEAD:refs/heads/one", "HEAD:refs/heads/two")
            git.command("commit", "--allow-empty", "-m", "second")
            second = git.command("rev-parse", "HEAD").stdout.strip()
            git.command("push", "origin", "HEAD:refs/heads/two")
            result = git.delete([{"name": "one", "sha": first}, {"name": "two", "sha": first}])
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(git.remote_heads(), {"one": first, "two": second})
            result = git.delete([{"name": "one", "sha": first}, {"name": "two", "sha": second}])
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(git.remote_heads(), {})


if __name__ == "__main__":
    unittest.main()
