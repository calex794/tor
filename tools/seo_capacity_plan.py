#!/usr/bin/env python3
"""S060: deterministic weekly/monthly admission, no writes to GitHub."""
from datetime import datetime, timedelta, timezone
import json
import os
from pathlib import Path
import subprocess
import sys

from audit_release_candidate import EvidenceError, GitHub, REPO, SHA

WEEKLY_CRON = "23 0 * * 0"
WORKFLOW_REF = f"{REPO}/.github/workflows/tor-seo-capacity.yml@refs/heads/main"
TIERS = {"200000", "1000000", "5000000"}


def choose_max_tier(event, requested, schedule=None, created_at=None):
    if event == "workflow_dispatch":
        if requested not in TIERS:
            raise ValueError("invalid manual tier")
        return requested
    if event != "schedule" or schedule != WEEKLY_CRON or requested:
        raise ValueError("unexpected capacity trigger")
    if not isinstance(created_at, str):
        raise ValueError("missing immutable workflow creation time")
    timestamp = datetime.fromisoformat(created_at.replace("Z", "+00:00"))
    if timestamp.tzinfo is None:
        raise ValueError("workflow creation time requires timezone")
    day = timestamp.astimezone(timezone.utc).date()
    # Sunday is the schedule date. Anchor delayed deliveries to their latest
    # Sunday; reruns use the original run creation time, not the current date.
    sunday = day - timedelta(days=(day.weekday() + 1) % 7)
    return "1000000" if sunday.day <= 7 else "200000"


def scheduled_creation(api, run_id, sha):
    if not run_id.isascii() or not run_id.isdecimal() or int(run_id) <= 0:
        raise ValueError("invalid workflow run ID")
    run = api.get(f"/repos/{REPO}/actions/runs/{run_id}")
    if (run.get("id") != int(run_id) or run.get("event") != "schedule"
            or run.get("head_branch") != "main" or run.get("head_sha") != sha):
        raise ValueError("workflow run is not the selected scheduled main SHA")
    return run.get("created_at")


def main():
    env = os.environ
    sha = env.get("EXPECTED_SHA", "")
    event = env.get("GITHUB_EVENT_NAME", "")
    try:
        if (env.get("GITHUB_ACTIONS") != "true"
                or env.get("GITHUB_REPOSITORY") != REPO
                or env.get("GITHUB_REF") != "refs/heads/main"
                or env.get("GITHUB_WORKFLOW_REF") != WORKFLOW_REF
                or not SHA.fullmatch(sha) or env.get("GITHUB_SHA") != sha
                or event not in {"schedule", "workflow_dispatch"}):
            raise ValueError("unexpected repository, workflow, event or SHA")
        if subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip() != sha:
            raise ValueError("checkout does not match selected SHA")
        subprocess.run(["git", "diff", "--quiet", "HEAD", "--"], check=True)
        requested = env.get("REQUESTED_CHAPTERS", "")
        if event == "schedule":
            payload = json.loads(Path(env["GITHUB_EVENT_PATH"]).read_text())
            created_at = scheduled_creation(
                GitHub(env.get("GITHUB_TOKEN", "")), env.get("GITHUB_RUN_ID", ""), sha
            )
            tier = choose_max_tier(event, requested, payload.get("schedule"), created_at)
        else:
            tier = choose_max_tier(event, requested)
        with open(env["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
            output.write(f"max_tier={tier}\n")
        print(f"SEO_CAPACITY_PLAN sha={sha} max_tier={tier} event={event}")
        return 0
    except (EvidenceError, ValueError, OSError, KeyError, AttributeError,
            subprocess.CalledProcessError) as exc:
        # Never echo API tokens, raw event bodies or subprocess arguments.
        print(f"SEO_CAPACITY_PLAN_REFUSED: {type(exc).__name__}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
