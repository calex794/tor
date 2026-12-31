#!/usr/bin/env python3
"""I-07/I-09 S062: observe a candidate RTS policy without changing CI gates."""
from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import re
import subprocess

from ci_test_map import (
    SUITE_JOB_IDS, SUITES, acceptance_event, suite_api_job_names, read_ci_event,
)
from select_feature_tests import select

ROOT = Path(__file__).resolve().parents[1]
POLICY = "existing-conservative-unforced-v1"
SCHEMA = 1
SHA = re.compile(r"[0-9a-f]{40}")
NUMBER = re.compile(r"[1-9][0-9]*")


def identity(env, payload):
    """Bind the plan to the exact synthetic merge, PR parents and run attempt."""
    pr = payload.get("pull_request", {})
    fields = {
        "source_sha": env.get("GITHUB_SHA", ""),
        "base_sha": pr.get("base", {}).get("sha", ""),
        "head_sha": pr.get("head", {}).get("sha", ""),
        "run_id": env.get("GITHUB_RUN_ID", ""),
        "attempt": env.get("GITHUB_RUN_ATTEMPT", ""),
    }
    for key in ("source_sha", "base_sha", "head_sha"):
        if not SHA.fullmatch(fields[key]) or fields[key] == "0" * 40:
            raise ValueError("invalid PR commit identity")
    for key in ("run_id", "attempt"):
        if not NUMBER.fullmatch(fields[key]):
            raise ValueError("invalid run identity")
    return fields


def eligible(env, payload):
    if env.get("GITHUB_EVENT_NAME") != "pull_request":
        return False
    pr = payload.get("pull_request")
    head_ref = env.get("GITHUB_HEAD_REF", "")
    return (isinstance(pr, dict) and pr.get("draft") is False
            and bool(head_ref) and not head_ref.startswith("test/")
            and acceptance_event("pull_request", head_ref) == "pull_request")


def git(root, *args):
    return subprocess.check_output(["git", *args], cwd=root, timeout=30)


def exact_paths(root, binding):
    actual = git(root, "rev-parse", "HEAD").decode("ascii").strip()
    parents = git(root, "show", "-s", "--format=%P", "HEAD").decode("ascii").split()
    if actual != binding["source_sha"] or parents != [binding["base_sha"], binding["head_sha"]]:
        raise ValueError("checkout does not match PR event merge parents")
    raw = git(root, "diff", "--no-ext-diff", "--no-renames", "--name-only",
              "-z", binding["base_sha"], actual, "--")
    return [p.decode("utf-8") for p in raw.split(b"\0") if p]


def job_names(suites):
    return sorted(job for suite, jobs in suite_api_job_names().items()
                  if suites[suite] for job in jobs)


def valid_suites(suites):
    return (isinstance(suites, dict) and set(suites) == set(SUITES)
            and all(type(value) is bool for value in suites.values()))


def envelope(status, **extra):
    return {"schema": SCHEMA, "policy": POLICY, "status": status, **extra}


def make_plan(root, env, payload):
    if not eligible(env, payload):
        return envelope("not_eligible")
    try:
        binding = identity(env, payload)
        paths = exact_paths(root, binding)
        # Reuse the current selector, WITHOUT the ready-PR full override.
        # Critical/unknown/shared changes remain full; no new allowlist.
        proposed = select(root, paths)
        suites = proposed["suites"]
        if not valid_suites(suites):
            raise ValueError("invalid candidate suite inventory")
        omitted = {name: not value for name, value in suites.items()}
        return envelope("planned", **binding, suites=suites,
                        mode=proposed["mode"], changed_paths=proposed["changed_paths"],
                        reasons=proposed["reasons"], packages=proposed["packages"],
                        selected_jobs=job_names(suites), omitted_jobs=job_names(omitted),
                        always_required_jobs=["select / select", "preflight", "ci-required"])
    except (OSError, ValueError, TypeError, KeyError, AttributeError,
            subprocess.SubprocessError) as exc:
        return envelope("unavailable", error=type(exc).__name__)


def compact(plan):
    keys = ("schema", "policy", "status", "source_sha", "base_sha",
            "head_sha", "run_id", "attempt", "suites")
    return {key: plan[key] for key in keys if key in plan}


def compare(binding, needs, env, payload):
    if not eligible(env, payload):
        return envelope("not_eligible")
    try:
        expected = identity(env, payload)
        if (binding.get("schema") != SCHEMA or binding.get("policy") != POLICY
                or binding.get("status") != "planned"
                or any(binding.get(k) != v for k, v in expected.items())):
            raise ValueError("missing or stale candidate")
        suites = binding["suites"]
        if not valid_suites(suites):
            raise ValueError("invalid candidate suite inventory")
        # No sample from quick drafts, partial actual selection or failed planner.
        if set(needs) != {"select", "preflight", *SUITE_JOB_IDS.values()}:
            raise ValueError("incomplete actual job inventory")
        selection = needs["select"]
        actual = json.loads(selection["outputs"]["suites"])
        preflight = needs["preflight"]
        if (selection["result"] != "success" or not valid_suites(actual)
                or not all(actual.values()) or preflight["result"] != "success"
                or preflight["outputs"]["mode"] != "full"):
            raise ValueError("not a full actual acceptance attempt")
        outcomes = {suite: needs[job]["result"] for suite, job in SUITE_JOB_IDS.items()}
        if any(value not in {"success", "failure", "skipped", "cancelled"}
               for value in outcomes.values()):
            raise ValueError("invalid suite outcome")
        omitted = sorted(s for s, enabled in suites.items() if not enabled)
        failures = sorted(s for s, outcome in outcomes.items() if outcome == "failure")
        possible_misses = sorted(set(omitted) & set(failures))
        incomplete = sorted(s for s, outcome in outcomes.items()
                            if outcome not in ("success", "failure"))
        if possible_misses:
            status = "possible_miss"
        elif incomplete:
            status = "incomplete"
        elif not omitted:
            status = "no_reduction"
        elif failures:
            status = "selected_failure"
        else:
            status = "clean_observation"
        skipped_jobs = job_names({s: not v for s, v in suites.items()})
        return envelope(status, **expected, suites=suites, suite_outcomes=outcomes,
                        omitted_suites=omitted, omitted_jobs=skipped_jobs,
                        selected_jobs=job_names(suites), possible_miss_suites=possible_misses,
                        failed_suites=failures, incomplete_suites=incomplete,
                        all_suite_outcomes_observed=not incomplete,
                        all_actual_suites_succeeded=all(v == "success" for v in outcomes.values()),
                        candidate_omitted_job_count=len(skipped_jobs),
                        actual_suite_job_count=len(job_names(actual)))
    except (ValueError, KeyError, TypeError, AttributeError) as exc:
        return envelope("unavailable", error=type(exc).__name__)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=("plan", "compare"))
    parser.add_argument("--report", type=Path, required=True)
    args = parser.parse_args()
    payload = read_ci_event(os.environ)
    if args.command == "plan":
        report = make_plan(ROOT, os.environ, payload)
        if output := os.environ.get("GITHUB_OUTPUT"):
            with Path(output).open("a", encoding="utf-8") as stream:
                stream.write("binding=" + json.dumps(compact(report), separators=(",", ":")) + "\n")
    else:
        try:
            binding = json.loads(os.environ.get("TOR_TIA_BINDING", ""))
            needs = json.loads(os.environ.get("TOR_TIA_NEEDS", ""))
            report = compare(binding, needs, os.environ, payload)
        except (ValueError, TypeError):
            report = envelope("unavailable", error="InvalidJSON")
    args.report.write_text(json.dumps(report, sort_keys=True, indent=2) + "\n", encoding="utf-8")
    print("TOR_TIA_SHADOW " + json.dumps(compact(report) if args.command == "plan" else report,
                                         sort_keys=True))
    if summary := os.environ.get("GITHUB_STEP_SUMMARY"):
        with Path(summary).open("a", encoding="utf-8") as stream:
            stream.write(f"TIA shadow ({args.command}): **{report['status']}**. "
                         "Diagnostic only; no tests skipped by TIA.\n")
            if args.command == "compare" and "omitted_jobs" in report:
                stream.write(f"Candidate would omit {report['candidate_omitted_job_count']}/"
                             f"{report['actual_suite_job_count']} suite jobs; "
                             f"possible missed failing suites: {len(report['possible_miss_suites'])}.\n")


if __name__ == "__main__":
    main()
