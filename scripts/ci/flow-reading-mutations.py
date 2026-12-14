#!/usr/bin/env python3
"""Run real PostgreSQL reading-oracle tests against one SQL mutant at a time."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
from urllib.parse import urlsplit

ROOT = Path(__file__).resolve().parents[2]
SQL = Path("crates/reading/src/repositories/audience/closed.sql")
MANIFEST = Path("scripts/ci/flow-reading-mutations.json")
TEST = "time::closed_oracle::closed_and_hourly_ports_match_independent_retained_fact_oracles"
COMMAND = [
    "cargo", "test", "--locked", "-p", "tor-reading", "--test",
    "audience_pg", TEST, "--", "--ignored", "--exact", "--test-threads=1",
]
PASS = "test result: ok. 1 passed; 0 failed"
FAIL = "test result: FAILED. 0 passed; 1 failed"
MARKERS = (
    "assertion `left == right` failed: closed reading oracle:",
    "assertion `left == right` failed: closed reading quality oracle:",
)


def check_database():
    url = urlsplit(os.environ.get("TEST_DATABASE_URL", ""))
    if (
        os.environ.get("FLOW_MUTATION_DISPOSABLE") != "1"
        or url.scheme not in {"postgres", "postgresql"}
        or url.hostname not in {"localhost", "127.0.0.1", "::1"}
        or url.username != "tor_app"
        or url.path != "/tor_ci"
        or url.query
        or url.fragment
    ):
        raise SystemExit("Require explicit consent and local disposable migrated tor_ci as tor_app")


def load_mutations(root):
    source = (root / SQL).read_text(encoding="utf-8")
    mutations = json.loads((root / MANIFEST).read_text(encoding="utf-8"))
    ids = set()
    for mutation in mutations:
        if mutation["id"] in ids:
            raise ValueError("Duplicate mutation ID")
        ids.add(mutation["id"])
        if source.count(mutation["before"]) != 1 or mutation["before"] == mutation["after"]:
            raise ValueError("Stale or ambiguous anchor: " + mutation["id"])
    return source, mutations


def classify(code, output):
    if code == 0 and PASS in output and TEST + " ... ok" in output:
        return "PASS"
    if (
        code != 0
        and FAIL in output
        and TEST + " ... FAILED" in output
        and any(marker in output for marker in MARKERS)
    ):
        return "KILLED"
    return "INVALID"


def run_test(worktree, env):
    try:
        result = subprocess.run(
            COMMAND, cwd=worktree, env=env, text=True, errors="replace",
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=1200,
            check=False,
        )
    except subprocess.TimeoutExpired:
        return "INVALID"
    return classify(result.returncode, result.stdout)


def run_campaign(worktree, env):
    source, mutations = load_mutations(worktree)
    file = worktree / SQL
    baseline = run_test(worktree, env)
    print(json.dumps({"baseline": baseline}), flush=True)
    if baseline != "PASS":
        return 1
    killed = 0
    for mutation in mutations:
        try:
            file.write_text(source.replace(mutation["before"], mutation["after"], 1), encoding="utf-8")
            outcome = run_test(worktree, env)
        finally:
            file.write_text(source, encoding="utf-8")
        status = "SURVIVED" if outcome == "PASS" else outcome
        killed += int(status == "KILLED")
        print(json.dumps({"id": mutation["id"], "status": status}), flush=True)
    final = run_test(worktree, env)
    print(json.dumps({"killed": killed, "total": len(mutations), "restored_baseline": final}), flush=True)
    return int(killed != len(mutations) or final != "PASS")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="Check manifest anchors without DB or mutations")
    args = parser.parse_args()
    _, mutations = load_mutations(ROOT)
    if args.check:
        print(json.dumps({"validated_anchors": len(mutations)}))
        return 0
    check_database()
    env = os.environ.copy()
    env["CARGO_TERM_COLOR"] = "never"
    with tempfile.TemporaryDirectory(prefix="tor-flow-mutations-") as temp:
        worktree = Path(temp) / "tree"
        # Separate source tree and build products; never patch the caller's checkout.
        env["CARGO_TARGET_DIR"] = str(Path(temp) / "target")
        subprocess.run(["git", "worktree", "add", "--detach", str(worktree), "HEAD"], cwd=ROOT, check=True)
        try:
            return run_campaign(worktree, env)
        finally:
            subprocess.run(["git", "worktree", "remove", "--force", str(worktree)], cwd=ROOT, check=True)


if __name__ == "__main__":
    raise SystemExit(main())
