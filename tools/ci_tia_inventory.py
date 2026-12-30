#!/usr/bin/env python3
"""TIA-02A: inventory observed Rust test identities from archived CI logs.

Read-only, diagnostic evidence; never a test selector or release receipt.
"""
from __future__ import annotations

import argparse
from collections import Counter
import json
from pathlib import Path, PurePosixPath
import re

from ci_test_map import KNOWN_PACKAGES, suite_api_job_names


SHA = re.compile(r"[0-9a-f]{40}")
ANSI = re.compile(r"\x1b\[[0-?]*[ -/]*[@-~]")
TIMESTAMP = re.compile(r"^\d{4}-\d\d-\d\dT\S+Z ")
HEADER = re.compile(
    r"Running (?:unittests )?([A-Za-z0-9_./-]+\.rs) \(([^()\s]+)\)"
)
PACKAGE_BINARY = re.compile(
    r"(?:^|/)build/(tor-[A-Za-z0-9_-]+)/[0-9a-f]+/out/([A-Za-z0-9_.-]+)$"
)
START = re.compile(r"running (\d+) tests?")
CASE = re.compile(
    r"test ([A-Za-z0-9_][A-Za-z0-9_:.-]*)( - should panic)?"
    r" \.\.\. (ok|FAILED|ignored)(?:,.*)?"
)
SUMMARY = re.compile(
    r"test result: (ok|FAILED)\. (\d+) passed; (\d+) failed; "
    r"(\d+) ignored; (\d+) measured; (\d+) filtered out"
    r"(?:; finished in [0-9.]+s)?"
)
FIELDS = ("passed", "failed", "ignored", "measured", "filtered_out")
SCENARIO_TOKEN = re.compile(r"(?<![A-Za-z0-9])s\d{3}(?![A-Za-z0-9])", re.I)


def normalized(line):
    return ANSI.sub("", TIMESTAMP.sub("", line)).strip()


def canonical_source(source):
    parts = PurePosixPath(source).parts
    return (bool(parts) and not source.startswith("/")
            and all(part not in ("..", ".") for part in parts)
            and PurePosixPath(source).as_posix() == source)


def new_block(header=None):
    return {
        "source": header[1] if header else None,
        "package": None, "binary": None,
        "starts": [], "summaries": [], "cases": [],
    }


def finish_block(block, number):
    """Only attribute names when one complete libtest block reconciles."""
    summaries = block["summaries"]
    rows = block["cases"]
    reasons = []
    if not block["package"]:
        reasons.append("no_unambiguous_package_binary")
    if len(block["starts"]) != 1 or len(summaries) != 1:
        reasons.append("missing_or_nested_libtest_boundary")
    if len(summaries) == 1:
        summary = summaries[0]
        observed = Counter(row["outcome"] for row in rows)
        if (block["starts"] != [len(rows)]
                or len({row["name"] for row in rows}) != len(rows)
                or summary["measured"] != 0
                or any(summary[field] != observed[field]
                       for field in ("passed", "failed", "ignored"))
                or (summary["result"] == "ok") != (summary["failed"] == 0)):
            reasons.append("case_rows_do_not_reconcile")
    result = {
        "invocation": number,
        "package": block["package"], "target_source": block["source"],
        "binary": block["binary"], "reported_starts": block["starts"],
        "reported_summaries": summaries,
        "observed_case_row_count": len(rows),
        "status": "unresolved" if reasons else "reconciled",
        "reasons": reasons,
    }
    # Never guess names/outcomes for nested, truncated or mixed blocks.
    if not reasons:
        for row in rows:
            row["logical_key"] = [block["package"], block["source"], row["name"]]
            row["scenario_name_hints"] = sorted({
                token.upper() for token in SCENARIO_TOKEN.findall(row["name"])
            })
        result["cases"] = rows
    return result


def parse_log(content):
    lines = [normalized(line) for line in content.splitlines()]
    current = None
    blocks = []
    checkouts = set()
    raw = Counter({field: 0 for field in FIELDS})
    raw_summaries = 0

    def close():
        nonlocal current
        if current is not None:
            blocks.append(finish_block(current, len(blocks) + 1))
            current = None

    for index, line in enumerate(lines):
        if ("git log -1 --format=" in line and index + 1 < len(lines)
                and SHA.fullmatch(lines[index + 1])):
            checkouts.add(lines[index + 1])
        header = HEADER.fullmatch(line)
        if header or line.startswith(("Running ", "Doc-tests ", "##[group]",
                                      "Post job cleanup")):
            close()
            if header:
                current = new_block(header)
                binary = PACKAGE_BINARY.search(header[2])
                if (binary and binary[1] in KNOWN_PACKAGES
                        and canonical_source(header[1])):
                    current.update(package=binary[1], binary=binary[2])
            continue
        start = START.fullmatch(line)
        case = CASE.fullmatch(line)
        summary = SUMMARY.fullmatch(line)
        if not (start or case or summary):
            continue
        if current is None:
            current = new_block()
        if start:
            current["starts"].append(int(start[1]))
        elif case:
            current["cases"].append({
                "name": case[1], "should_panic": bool(case[2]),
                "outcome": {"ok": "passed", "FAILED": "failed",
                            "ignored": "ignored"}[case[3]],
            })
        else:
            counts = dict(zip(FIELDS, map(int, summary.groups()[1:])))
            raw.update(counts)
            raw_summaries += 1
            current["summaries"].append({"result": summary[1], **counts})
    close()
    return {
        "checkout_sha_observations": sorted(checkouts),
        "raw_summary_count": raw_summaries, "raw_summary_totals": dict(raw),
        "blocks": blocks,
    }


def positive_int(value):
    return type(value) is int and value > 0


def expected_jobs():
    suites = {job: suite for suite, jobs in suite_api_job_names().items()
              for job in jobs}
    return {**suites, "select / select": None, "preflight": None,
            "ci-required": None}


def validate_manifest(run, payload):
    if (run.get("name") != "TOR integration CI"
            or run.get("status") != "completed"
            or not positive_int(run.get("id"))
            or not positive_int(run.get("run_attempt"))
            or not isinstance(run.get("head_sha"), str)
            or not SHA.fullmatch(run["head_sha"])):
        raise ValueError("expected completed TOR integration CI run metadata")
    jobs = payload["jobs"]
    if (not isinstance(jobs, list) or type(payload.get("total_count")) is not int
            or payload["total_count"] != len(jobs)):
        raise ValueError("job listing missing pages")
    ids, names = set(), set()
    expected = expected_jobs()
    for job in jobs:
        if (job.get("run_id") != run["id"]
                or job.get("run_attempt") != run["run_attempt"]
                or job.get("head_sha") != run["head_sha"]
                or not positive_int(job.get("id"))
                or job["id"] in ids or job.get("name") not in expected
                or job["name"] in names):
            raise ValueError("mismatched attempt or unknown/duplicate job")
        ids.add(job["id"])
        names.add(job["name"])
    return sorted(jobs, key=lambda job: job["name"])


def inventory(run, payload, read_log):
    jobs = validate_manifest(run, payload)
    expected = expected_jobs()
    missing_jobs = sorted(set(expected) - {job["name"] for job in jobs})
    observed, outcomes = [], {}
    raw = Counter({field: 0 for field in FIELDS})
    raw_summaries = 0
    resolved_count = 0
    unresolved_count = 0
    named_outcomes = Counter()
    checkout_ids = set()
    all_checkout_known = True
    for job in jobs:
        evidence = {
            "job_id": job["id"], "job_name": job["name"],
            "suite": expected[job["name"]],
            "status": job.get("status"), "conclusion": job.get("conclusion"),
        }
        try:
            content = read_log(job["id"])
        except (OSError, UnicodeError):
            content = None
        if content is None or not content.strip():
            all_checkout_known = False
            observed.append({**evidence, "log_available": False})
            continue
        parsed = parse_log(content)
        shas = parsed["checkout_sha_observations"]
        all_checkout_known &= len(shas) == 1
        checkout_ids.update(shas)
        raw.update(parsed["raw_summary_totals"])
        raw_summaries += parsed["raw_summary_count"]
        for block in parsed["blocks"]:
            if block["status"] != "reconciled":
                unresolved_count += 1
                continue
            resolved_count += 1
            for case in block["cases"]:
                named_outcomes[case["outcome"]] += 1
                key = tuple(case["logical_key"])
                outcomes.setdefault(key, set()).add(case["outcome"])
        observed.append({**evidence, "log_available": True, **parsed})
    complete_jobs = not missing_jobs and all(j["status"] == "completed" for j in observed)
    complete_logs = complete_jobs and all(j["log_available"] for j in observed)
    consistent = complete_logs and all_checkout_known and len(checkout_ids) == 1
    if run.get("event") == "push":
        consistent &= checkout_ids == {run["head_sha"]}
    summary = {
        "expected_jobs": len(expected), "observed_jobs": len(observed),
        "missing_jobs": missing_jobs,
        "available_logs": sum(j["log_available"] for j in observed),
        "complete_job_listing_and_logs": complete_logs,
        "all_jobs_success": complete_jobs and all(
            j["conclusion"] == "success" for j in observed),
        "checkout_identity_consistent": consistent,
        "checkout_sha_observations": sorted(checkout_ids),
        "raw_summary_count": raw_summaries, "raw_summary_totals": dict(raw),
        "reconciled_blocks": resolved_count, "unresolved_blocks": unresolved_count,
        "reconciled_named_outcomes": dict(sorted(named_outcomes.items())),
        "observed_logical_test_keys": len(outcomes),
        "keys_observed_passed": sum("passed" in v for v in outcomes.values()),
        "keys_observed_failed": sum("failed" in v for v in outcomes.values()),
        "keys_observed_ignored_without_named_pass": sum(
            "ignored" in v and "passed" not in v for v in outcomes.values()),
    }
    return {
        "schema": "tor_tia_observed_rust_tests_v1",
        "run_id": run["id"], "run_attempt": run["run_attempt"],
        "workflow_head_sha": run["head_sha"], "event": run.get("event"),
        "workflow_conclusion": run.get("conclusion"),
        "summary": summary, "jobs": observed,
        "limitations": [
            "Raw summaries include repeated and child-process invocations.",
            "Only reconciled names receive candidate logical identities.",
            "A logical key groups names across binaries/profiles; not proof of equivalent executions.",
            "Job and binary identify observations; exact Cargo features are not inferred.",
            "Ignored-without-named-pass may have run in an unresolved block or another workflow.",
            "Scenario tokens are name hints, not verified business scenario coverage.",
            "Browser, Python, JS, shell assertions and undiscovered tests need separate inventory.",
            "A complete log listing is not a complete test catalogue or selection authorization.",
            "Logs and checkout observations are diagnostic, not trusted gate evidence.",
        ],
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", type=Path, required=True)
    parser.add_argument("--jobs", type=Path, required=True)
    parser.add_argument("--logs", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    run = json.loads(args.run.read_text(encoding="utf-8"))
    jobs = json.loads(args.jobs.read_text(encoding="utf-8"))
    report = inventory(run, jobs, lambda job: (args.logs / f"{job}.log").read_text(
        encoding="utf-8"))
    args.output.write_text(json.dumps(report, indent=2, sort_keys=True) + "\n",
                           encoding="utf-8")
    print("TOR_TIA_INVENTORY " + json.dumps(report["summary"], sort_keys=True))


if __name__ == "__main__":
    main()
