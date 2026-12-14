#!/usr/bin/env python3
"""Run real PostgreSQL independent FLOW oracles against one mutant at a time."""
import argparse
import json
import os
from pathlib import Path
import re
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


def select_campaign(name):
    global SQL, MANIFEST, TEST, COMMAND, MARKERS
    if name == "reading":
        return
    if name.startswith("html-"):
        base = Path("crates/traffic_behavior/src/repositories")
        TEST = "html_oracle::counters::ril_batches_and_closed_html_reports_match_independent_input_ledger"
        if name == "html-materialization":
            SQL = base / "postgres/observed_flow.rs"
            marker = "HTML materialization oracle:"
        elif name == "html-counters":
            SQL = base / "audience/observed.sql"
            marker = "HTML report oracle:"
        elif name == "html-health":
            SQL = base / "html_health/read.rs"
            TEST = "html_oracle::coverage::html_health_matches_independent_interval_and_loss_oracle"
            marker = "HTML coverage oracle:"
        else:
            raise ValueError("Unknown HTML mutation campaign")
        MANIFEST = Path("scripts/ci/flow-" + name + "-mutations.json")
        MARKERS = ("assertion `left == right` failed: " + marker,)
        COMMAND = [
            "cargo", "test", "--locked", "-p", "tor-traffic_behavior", "--test",
            "ril_rollups_pg", TEST, "--", "--ignored", "--exact", "--test-threads=1",
        ]
        return
    base = Path("crates/recommendations/src/repositories/exposure")
    if name == "exposure-counters":
        SQL = base / "report.rs"
        MANIFEST = Path("scripts/ci/flow-exposure-counters-mutations.json")
        TEST = "oracle::aggregates::closed_counter_reports_match_independent_source_and_group_oracle"
        marker = "exposure counters oracle:"
    elif name == "exposure-health":
        SQL = base / "health/read.rs"
        MANIFEST = Path("scripts/ci/flow-exposure-health-mutations.json")
        TEST = "oracle::health::closed_health_reports_match_independent_coverage_oracle"
        marker = "exposure coverage oracle:"
    else:
        raise ValueError("Unknown mutation campaign")
    MARKERS = ("assertion `left == right` failed: " + marker,)
    COMMAND = [
        "cargo", "test", "--locked", "-p", "tor-recommendations", "--test",
        "flow_genres_pg", TEST, "--", "--ignored", "--exact", "--test-threads=1",
    ]


def check_database():
    if os.environ.get("FLOW_MUTATION_DISPOSABLE") != "1":
        raise SystemExit("Require explicit consent for disposable PostgreSQL")
    port = int(os.environ.get("FLOW_TEST_PG_PORT", "5432"))
    if not 1 <= port <= 65535:
        raise SystemExit("Invalid disposable PostgreSQL port")
    for key, role in (("TEST_DATABASE_URL", "tor_app"), ("MIGRATOR_URL", "tor_migrator")):
        url = urlsplit(os.environ.get(key, ""))
        if (
            url.scheme not in {"postgres", "postgresql"}
            or url.hostname != "127.0.0.1"
            or (url.port or 5432) != port
            or url.username != role
            or url.path != "/tor_ci"
            or url.query
            or url.fragment
        ):
            raise SystemExit("Require loopback disposable tor_ci with expected role: " + key)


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


def check_classifier():
    ok = TEST + " ... ok\n" + PASS
    failed = TEST + " ... FAILED\n" + FAIL + "\n" + MARKERS[0]
    cases = (
        (0, ok, "PASS"),
        (101, failed, "KILLED"),
        (101, TEST + " ... FAILED\n" + FAIL + "\nsetup panic", "INVALID"),
        (101, "error: could not compile", "INVALID"),
        (0, "test result: ok. 0 passed; 0 failed", "INVALID"),
        (101, MARKERS[0], "INVALID"),
        (0, failed, "INVALID"),
        (101, ok, "INVALID"),
    )
    for code, output, expected in cases:
        if classify(code, output) != expected:
            raise RuntimeError("Incorrect mutation result classification: " + expected)
    return len(cases)


def run_test(worktree, env):
    try:
        result = subprocess.run(
            COMMAND, cwd=worktree, env=env, text=True, errors="replace",
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=1200,
            check=False,
        )
    except subprocess.TimeoutExpired:
        print("Exact oracle test timed out", flush=True)
        return "INVALID"
    status = classify(result.returncode, result.stdout)
    if status == "INVALID":
        # The job uses synthetic credentials, but never emit connection URLs.
        tail = re.sub(r"postgres(?:ql)?://[^\s]+", "[database URL redacted]", result.stdout[-4000:])
        print(tail, flush=True)
    return status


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
    parser.add_argument(
        "--campaign",
        choices=(
            "reading", "exposure-counters", "exposure-health",
            "html-materialization", "html-counters", "html-health",
        ),
        default="reading",
    )
    args = parser.parse_args()
    select_campaign(args.campaign)
    _, mutations = load_mutations(ROOT)
    if args.check:
        print(json.dumps({"validated_anchors": len(mutations), "classifier_controls": check_classifier()}))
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
