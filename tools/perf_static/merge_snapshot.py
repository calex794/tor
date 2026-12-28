"""Identify the exact two-parent GitHub merge snapshot under analysis."""
import re
import subprocess
import sys


def resolve(scan_sha, event_base, pr_head, cwd=None):
    if not all(re.fullmatch(r"[0-9a-f]{40}", value)
               for value in (scan_sha, event_base, pr_head)):
        raise ValueError("invalid merge snapshot revision")

    def git(*args):
        return subprocess.check_output(["git", *args], cwd=cwd, text=True).strip()

    if git("rev-parse", "HEAD") != scan_sha:
        raise ValueError("checked out revision differs from scan revision")
    header = git("cat-file", "-p", scan_sha).split("\n\n", 1)[0]
    parents = [line.removeprefix("parent ") for line in header.splitlines()
               if line.startswith("parent ")]
    if (len(parents) != 2 or parents[0] == parents[1]
            or parents[1] != pr_head):
        raise ValueError("expected two-parent merge of the event PR head")
    if not all(re.fullmatch(r"[0-9a-f]{40}", parent)
               and git("cat-file", "-t", parent) == "commit" for parent in parents):
        raise ValueError("merge parents must be available commit objects")
    # The event base can lag the actual base used by GitHub to create SCAN_SHA.
    # It is evidence only; never compare against an unrelated event snapshot.
    return parents[0]


if __name__ == "__main__":
    if len(sys.argv) != 4:
        raise SystemExit("usage: merge_snapshot.py SCAN_SHA EVENT_BASE_SHA PR_HEAD_SHA")
    print(resolve(*sys.argv[1:]))
