#!/usr/bin/env python3
"""Best-effort, read-only early exit for selected heavy PR acceptance steps."""
import http.client
import json
import os
import re
import signal
import subprocess
import sys
import time
from urllib.request import HTTPRedirectHandler, Request, build_opener

from ci_test_map import acceptance_event, suite_api_job_names

TOKEN_ENV = "TOR_CI_SMART_ABORT_TOKEN"
ABORT_CODE = 75
INTERVAL = 20
HEAVY_INTERVAL = 30
API_BACKOFF = 60
HEAVY_JOBS = {"sealed-remote-copy", "purchased-v1-recovery", "s3-cover-build"}
CRITICAL = {"migrations", "crypto"}
WATCHED = {"rust", "postgres", "rec_browser", "reading_analytics",
           "migrations", "reader_browser", "visual", "cover_browser",
           "image", "crypto", "storage_s3"}
# Never count a supervised job as independent evidence of failure.
NAMES = {name: suite for suite, names in suite_api_job_names().items()
         if suite in WATCHED for name in names}


def target(env):
    job = env.get("GITHUB_JOB", "")
    if job == "paid-private-e2e" and env.get("TOR_PAID_E2E_LANE") == "paid":
        return job
    return job if job in HEAVY_JOBS else None


def enabled(env):
    ref = env.get("GITHUB_HEAD_REF", "")
    segments = "-" + ref.replace("/", "-") + "-"
    return (env.get("GITHUB_ACTIONS") == "true"
            and env.get("GITHUB_WORKFLOW") == "TOR integration CI"
            and target(env) is not None
            and acceptance_event(env.get("GITHUB_EVENT_NAME", ""), ref) == "pull_request"
            and not any(marker in segments for marker in (
                "-test-coverage-", "-drop-u-scale-reader-", "-ci-diagnostics-",
                "-drop-u-scale-million-"))
            and not ref.startswith("test/drop-u-release-consolidated-")
            and env.get("TOR_CI_DROP_U_READER_LOAD") != "1")


def scope(env):
    repo = env.get("GITHUB_REPOSITORY", "")
    if (not re.fullmatch(r"[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+", repo)
            or any(part in (".", "..") for part in repo.split("/"))):
        raise ValueError("invalid repository")
    run, attempt = (int(env.get(key, "0")) for key in (
        "GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT"))
    if min(run, attempt) <= 0:
        raise ValueError("invalid run scope")
    return repo, run, attempt


def failed_suites(payload, run, attempt):
    jobs = payload.get("jobs") if isinstance(payload, dict) else None
    if not isinstance(jobs, list) or payload.get("total_count") != len(jobs):
        raise ValueError("incomplete job inventory")
    failed = set()
    for job in jobs:
        if (not isinstance(job, dict) or job.get("run_id") != run
                or job.get("run_attempt") != attempt
                or not isinstance(job.get("name"), str)):
            raise ValueError("wrong or malformed job scope")
        suite = NAMES.get(job["name"])
        if (suite and job.get("status") == "completed"
                and job.get("conclusion") in ("failure", "timed_out")):
            failed.add(suite)
    return failed


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


def api_poll(token, repo, run, attempt):
    url = (f"https://api.github.com/repos/{repo}/actions/runs/{run}"
           f"/attempts/{attempt}/jobs?per_page=100")
    request = Request(url, headers={"Authorization": f"Bearer {token}",
                                   "Accept": "application/vnd.github+json",
                                   "X-GitHub-Api-Version": "2022-11-28"})
    with build_opener(NoRedirect()).open(request, timeout=5) as response:
        payload = json.load(response)
    return failed_suites(payload, run, attempt)


def should_abort(failed):
    return bool(failed & CRITICAL) or len(failed) >= 3


def exit_code(status):
    return status if status >= 0 else 128 - status


def terminate_group(process, grace=5):
    # The acceptance script, Cargo, pipes and ordinary descendants share a
    # separate POSIX process group. Runner cleanup handles external services.
    try:
        os.killpg(process.pid, signal.SIGTERM)
    except ProcessLookupError:
        pass
    try:
        process.wait(timeout=grace)
    except subprocess.TimeoutExpired:
        pass
    # A descendant may outlive the group leader or ignore SIGTERM.
    try:
        os.killpg(process.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    process.wait()


def supervise(command, poll, env, interval=INTERVAL, grace=5):
    child_env = dict(env)
    child_env.pop(TOKEN_ENV, None)
    started = time.monotonic()
    process = subprocess.Popen(command, env=child_env, start_new_session=True)
    unavailable = False
    try:
        while process.poll() is None:
            try:
                failed = poll()
            except (OSError, ValueError, TypeError, http.client.HTTPException) as exc:
                if not unavailable:
                    print(f"TOR_CI_SMART_ABORT_API_UNAVAILABLE {type(exc).__name__}", flush=True)
                unavailable = True
            else:
                unavailable = False
                if process.poll() is None and should_abort(failed):
                    print("TOR_CI_SMART_ABORT_STOP failed=" + ",".join(sorted(failed))
                          + f" elapsed_s={time.monotonic() - started:.1f}", flush=True)
                    terminate_group(process, grace)
                    return ABORT_CODE
            try:
                return exit_code(process.wait(timeout=max(interval, API_BACKOFF)
                                                   if unavailable else interval))
            except subprocess.TimeoutExpired:
                pass
        return exit_code(process.returncode)
    except BaseException:
        terminate_group(process, grace)
        raise


def main():
    command = sys.argv[1:]
    if not command:
        return 2
    token = os.environ.pop(TOKEN_ENV, "")
    if not token or not enabled(os.environ):
        os.execvp(command[0], command)
    try:
        repo, run, attempt = scope(os.environ)
    except ValueError:
        print("TOR_CI_SMART_ABORT_DISABLED invalid run scope", flush=True)
        os.execvp(command[0], command)
    for sig in (signal.SIGTERM, signal.SIGINT):
        signal.signal(sig, lambda received, _: sys.exit(128 + received))
    job = target(os.environ)
    interval = HEAVY_INTERVAL if job in HEAVY_JOBS else INTERVAL
    print(f"TOR_CI_SMART_ABORT_ACTIVE job={job} run={run} attempt={attempt} interval={interval}",
          flush=True)
    return supervise(command, lambda: api_poll(token, repo, run, attempt),
                     os.environ, interval=interval)


if __name__ == "__main__":
    sys.exit(main())
