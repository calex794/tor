#!/usr/bin/env python3
"""Audit ignored tests without executing tests, fixtures or external services."""
import argparse
from collections import defaultdict
import hashlib
import json
from pathlib import Path
import re

from ignored_test_log import parse_log
from ignored_test_windows import review_windows


def category(reason):
    """Review hint only. Never infer that a fixture is safe to run."""
    text = reason.lower()
    if re.search(r"private child|child of |child after|fixture probe", text):
        return "fixture_child_review"
    if (re.search(r"yandex|remote provider|explicit operator intent|manual only", text)
            and not re.search(r"never a remote provider|no remote provider", text)):
        return "operator_manual_review"
    if re.search(r"sealed-remote-copy|physical pitr|restored db|promoted i-11|physical webcrypto|pg_dump|pg_restore", text):
        return "restore_lifecycle"
    if re.search(r"benchmark|100,000|100000|100k|f-02 load", text):
        return "load_benchmark"
    pg = re.search(r"postgres|pg18|tor_ci|test_database_url|legacy analytics|retirement 19", text)
    if re.search(r"minio|(?:^|[^a-z])s3(?:[^a-z]|$)", text):
        return "postgres_storage" if pg else "storage"
    if re.search(r"chromium|playwright|schemathesis|browser-ci|reader-browser", text):
        return "browser_api"
    return "postgres" if pg else "other_review"


def build_audit(source_sha, jobs):
    if not re.fullmatch(r"[0-9a-f]{40}", source_sha):
        raise ValueError("invalid checkout SHA")
    baseline = {}
    runtime_hits = defaultdict(set)
    runtime_candidates = defaultdict(set)
    receipts = []
    job_ids = set()
    for job in jobs:
        role = job["role"]
        job_id = job["job_id"]
        if (role not in {"default", "s3", "runtime"} or job_id in job_ids
                or type(job_id) is not int or job_id <= 0
                or type(job["run_id"]) is not int or job["run_id"] <= 0
                or job["source_sha"] != source_sha or job["conclusion"] != "success"):
            raise ValueError("duplicate, failed or mismatched CI job")
        job_ids.add(job_id)
        evidence = parse_log(job["content"])
        receipts.append({
            **{key: job[key] for key in ("job_id", "run_id", "role")},
            **{key: value for key, value in evidence.items() if key not in {"ignored", "passed"}},
        })
        if role == "runtime":
            for key in evidence["passed"]:
                runtime_hits[key].add(job_id)
            if evidence["status"] in {"ambiguous_job", "partial_job"}:
                for key in review_windows(job["content"]):
                    runtime_candidates[key].add(job_id)
            continue
        if role in baseline or evidence["status"] != "attributed":
            raise ValueError("duplicate or incomplete ordinary profile: " + role)
        rows = dict(evidence["ignored"])
        if len(rows) != evidence["reported_ignored"]:
            raise ValueError("duplicate or incomplete ignored test identity: " + role)
        baseline[role] = rows
    if set(baseline) != {"default", "s3"}:
        raise ValueError("both ordinary profiles are required")
    if not any(row["role"] == "runtime" for row in receipts):
        raise ValueError("at least one runtime job is required")

    files = []
    counts = defaultdict(lambda: {"total": 0, "matched": 0, "unresolved": 0})
    for key in sorted(baseline["default"].keys() | baseline["s3"].keys()):
        reasons = {name: rows[key] for name, rows in baseline.items() if key in rows}
        categories = {category(reason) for reason in reasons.values()}
        hint = next(iter(categories)) if len(categories) == 1 else "conflicting_reason_review"
        matched = sorted(runtime_hits.get(key, ()))
        status = "named_success_observed" if matched else "execution_not_attributed"
        files.append({
            "package": key[0], "target": key[1], "test": key[2],
            "ignore_reasons": reasons, "category_hint": hint,
            "status": status, "successful_runtime_jobs": matched,
            "review_candidate_jobs": sorted(runtime_candidates.get(key, ())) if not matched else [],
        })
        counts[hint]["total"] += 1
        counts[hint]["matched" if matched else "unresolved"] += 1
    common = baseline["default"].keys() & baseline["s3"].keys()
    matched = sum(row["status"] == "named_success_observed" for row in files)
    return {
        "schema": "tor_ignored_test_audit_v1", "source_sha": source_sha,
        "summary": {
            "default_ignored": len(baseline["default"]),
            "s3_ignored": len(baseline["s3"]), "common": len(common),
            "unique_ignored": len(files), "named_success_observed": matched,
            "execution_not_attributed": len(files) - matched,
            "review_candidate_count": sum(bool(row["review_candidate_jobs"]) for row in files),
            "by_category_hint": dict(sorted(counts.items())),
        },
        "jobs": receipts, "tests": files,
        "limitations": [
            "Test identity is package, Cargo target source and full libtest name.",
            "Named success is harness evidence, not proof of meaningful assertions or identical feature flags.",
            "Reason categories are review hints, not permission to execute ignored tests.",
            "Ambiguous child-process logs and incomplete blocks never create success evidence.",
            "Isolated-window review candidates require manual process attribution and do not count as named successes.",
            "Absence of attributed success is not proof of nonexecution.",
            "Offline audit cannot authenticate CI metadata; verify successful jobs and checkout SHA before supplying logs.",
        ],
    }


def load_jobs(manifest_path, manifest):
    root = manifest_path.resolve().parent
    jobs = []
    for row in manifest["jobs"]:
        relative = Path(row["log"])
        file = root / relative
        if (relative.is_absolute() or ".." in relative.parts or file.resolve() != file
                or not file.is_file() or file.stat().st_size > 64 * 1024 * 1024):
            raise ValueError("missing, unsafe or oversized job log")
        data = file.read_bytes()
        if hashlib.sha256(data).hexdigest() != row["log_sha256"]:
            raise ValueError("job log digest mismatch")
        jobs.append({**row, "content": data.decode("utf-8")})
    return jobs


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--manifest", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    manifest = json.loads(args.manifest.read_text(encoding="utf-8"))
    report = build_audit(manifest["source_sha"], load_jobs(args.manifest, manifest))
    with args.output.open("x", encoding="utf-8") as output:
        json.dump(report, output, ensure_ascii=False, indent=2)
        output.write("\n")
    print("GLOBAL_IGNORED_AUDIT " + json.dumps(report["summary"], sort_keys=True))


if __name__ == "__main__":
    main()
