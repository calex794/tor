#!/usr/bin/env python3
"""Build a bounded retention plan from earlier successful real site workflows."""

import argparse
import json
import os
import re
import sys
from urllib.request import Request, urlopen

REPO = "calex794/tor"
WORKFLOW = ".github/workflows/tor-update-site.yml"
SHA = re.compile(r"[0-9a-f]{40}")
URL = ("https://api.github.com/repos/" + REPO +
       "/actions/workflows/tor-update-site.yml/runs"
       "?branch=main&event=workflow_dispatch&status=success&per_page=100")


def plan(target, run_number, runs):
    if not SHA.fullmatch(target) or run_number <= 0 or not isinstance(runs, list):
        raise ValueError("invalid retention input")
    successful = {}
    for run in runs:
        if not isinstance(run, dict):
            continue
        repo = run.get("head_repository")
        number, sha = run.get("run_number"), run.get("head_sha")
        if (run.get("path") != WORKFLOW or run.get("head_branch") != "main"
                or run.get("event") != "workflow_dispatch"
                or run.get("status") != "completed" or run.get("conclusion") != "success"
                or not isinstance(repo, dict) or repo.get("full_name") != REPO
                or type(number) is not int or not 0 < number < run_number
                or not isinstance(sha, str) or not SHA.fullmatch(sha) or sha == target):
            continue
        successful[sha] = max(successful.get(sha, 0), number)
    ordered = sorted(successful, key=lambda sha: (-successful[sha], sha))[:100]
    if not ordered:
        raise ValueError("no prior successful site releases")
    return ("TOR_RELEASE_RETENTION 1\n" + target + "\n"
            + "\n".join(ordered) + "\n").encode("ascii")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--sha", required=True)
    parser.add_argument("--run-number", type=int, required=True)
    args = parser.parse_args()
    try:
        token = os.environ.get("GITHUB_TOKEN")
        if not token:
            raise ValueError("missing read-only token")
        request = Request(URL, headers={"Accept": "application/vnd.github+json"})
        request.add_unredirected_header("Authorization", "Bearer " + token)
        with urlopen(request, timeout=20) as response:
            if response.geturl() != URL:
                raise ValueError("unexpected API redirect")
            raw = response.read(16 * 1024 * 1024 + 1)
        if len(raw) > 16 * 1024 * 1024:
            raise ValueError("history response too large")
        sys.stdout.buffer.write(plan(args.sha, args.run_number, json.loads(raw)["workflow_runs"]))
        return 0
    except (OSError, ValueError, TypeError, KeyError):
        print("TOR_RETENTION_HISTORY_UNAVAILABLE", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
