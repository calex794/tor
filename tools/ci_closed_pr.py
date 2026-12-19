"""I-07: retire only obsolete pull_request CI. Without --apply this is read-only."""
import argparse
from datetime import datetime
import json
import os
import re
import time
from urllib.error import HTTPError
from urllib.parse import urlencode
from urllib.request import build_opener, HTTPRedirectHandler, Request


REPOSITORY = "calex794/tor"
ACTIVE = ("in_progress", "queued", "pending", "requested", "waiting")
# Opt in CI explicitly. New workflows, deployment and release jobs are never
# candidates just because they happen to listen to pull_request.
CHECKS = frozenset(f".github/workflows/{name}.yml" for name in (
    "flow-next-real-ttl", "flow-reading-mutations", "flow-reading-session",
    "perf-static-import-ab", "perf-static-pack-cpu", "perf-static-pilot",
    "rec-feedback-acceptance", "reuse-audit", "rules", "rust-modernization-audit",
    "rustsec", "tor-f04-sandbox", "tor-fallback-edge", "tor-flow-scale-30",
    "tor-fuzz-mutation", "tor-global-coverage", "tor-home-unified",
    "tor-http-load", "tor-integration", "tor-rust-fuzz",
))


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


class GitHub:
    def __init__(self):
        self.http = build_opener(NoRedirect)
        self.headers = {
            "Authorization": "Bearer " + os.environ["GITHUB_TOKEN"],
            "Accept": "application/vnd.github+json",
            "X-GitHub-Api-Version": "2022-11-28",
        }

    def request(self, path, *, method="GET", **params):
        url = f"https://api.github.com/repos/{REPOSITORY}/{path}"
        if params:
            url += "?" + urlencode(params)
        req = Request(url, method=method, headers=self.headers)
        with self.http.open(req, timeout=15) as result:
            if method == "POST":
                if result.status != 202:
                    raise RuntimeError(f"Unexpected cancellation response {result.status}")
                return None
            return json.load(result)

    def pages(self, path, key=None, **params):
        page = 1
        while True:
            result = self.request(path, page=page, per_page=100, **params)
            items = result[key] if key else result
            yield from items
            # GitHub caps filtered workflow-run searches at 1,000 matches.
            if len(items) < 100 or (path == "actions/runs" and page == 10):
                return
            page += 1

    def runs(self, branch):
        filters = {"branch": branch} if branch else {}
        for status in ACTIVE:
            yield from self.pages("actions/runs", "workflow_runs", event="pull_request",
                                  status=status, **filters)

    def pulls(self, owner, branch):
        return list(self.pages("pulls", state="all", head=f"{owner}:{branch}"))

    def cancel(self, run_id):
        try:
            self.request(f"actions/runs/{run_id}/cancel", method="POST")
        except HTTPError as exc:
            if exc.code != 409:
                raise
            # A race with completion or another cleanup is harmless. A later
            # sweep checks any remaining active run, without using force-cancel.
            return False
        return True


def source(run):
    repo = run.get("head_repository") or {}
    return repo.get("id"), run.get("head_branch")


def pr_source(pr):
    head = pr["head"]
    return (head.get("repo") or {}).get("id"), head.get("ref")


def eligible(run):
    repo_id, branch = source(run)
    return (
        run.get("event") == "pull_request" and run.get("status") in ACTIVE
        and run.get("run_attempt") == 1 and run.get("conclusion") is None
        and (run.get("repository") or {}).get("full_name") == REPOSITORY
        and run.get("path") in CHECKS and isinstance(run.get("id"), int)
        and bool(repo_id and branch and run.get("created_at"))
        and branch not in ("main", "release", "releases")
        and not branch.startswith(("release/", "releases/"))
        and bool(re.fullmatch(r"[a-f0-9]{40}", run.get("head_sha") or ""))
    )


def closed_owner(run, pulls):
    """The API often drops pull_requests on closure, even for the final SHA.

    Identify the unique PR alive at enqueue time for the exact fork ID and
    branch. This covers superseded SHAs. A live or ambiguous branch is a veto.
    """
    when = datetime.fromisoformat(run["created_at"])
    matches = []
    for pr in pulls:
        if pr_source(pr) != source(run):
            continue
        if pr.get("state") != "closed" or not pr.get("closed_at"):
            return None
        created = datetime.fromisoformat(pr["created_at"])
        closed = datetime.fromisoformat(pr["closed_at"])
        if created <= when <= closed:
            matches.append(pr["number"])
    if len(matches) != 1:
        return None
    linked = run.get("pull_requests")
    if not isinstance(linked, list) or any(p.get("number") != matches[0] for p in linked):
        return None
    return matches[0]


def cleanup(api, *, target=None, apply=False):
    branch = None
    if target is not None:
        pr = api.request(f"pulls/{target}")
        repo_id, branch = pr_source(pr)
        if pr["state"] != "closed" or not repo_id or not branch:
            return []
    # Snapshot all pages before mutating a queue whose page boundaries can move.
    runs = {run["id"]: run for run in api.runs(branch) if eligible(run)}
    history = {}
    selected = []
    for run_id, run in runs.items():
        key = source(run)
        if target is not None and key != (repo_id, branch):
            continue
        if key not in history:
            owner = run["head_repository"]["owner"]["login"]
            history[key] = api.pulls(owner, key[1])
        number = closed_owner(run, history[key])
        if not number or (target is not None and number != target):
            continue
        # The PR may have been reopened, the run completed or manually rerun.
        try:
            current = api.request(f"actions/runs/{run_id}")
        except HTTPError as exc:
            if exc.code != 404:
                raise
            print(f"Run {run_id} no longer accessible, skipping.")
            continue
        if not eligible(current) or source(current) != key or any(
            current[k] != run[k] for k in ("id", "head_sha", "path", "created_at")
        ):
            continue
        fresh = api.request(f"pulls/{number}")
        if closed_owner(current, [fresh]) != number:
            continue
        if not apply:
            result = "would cancel"
        elif api.cancel(run_id):
            result = "cancellation requested"
        else:
            result = "conflict, no force-cancel"
        print(f"PR #{number} run {run_id} {current['path']}: {result}")
        selected.append(run_id)
    print(f"Eligible CI runs: {len(runs)}. Verified obsolete: {len(selected)}.")
    return selected


def verify_sweep(api, selected):
    """A 202 only acknowledges the request. Recheck once for the whole batch."""
    if not selected:
        return
    time.sleep(20)
    for run_id in selected:
        try:
            run = api.request(f"actions/runs/{run_id}")
        except HTTPError as exc:
            if exc.code != 404:
                raise
            print(f"::warning::Run {run_id} no longer accessible after cleanup")
            continue
        if run.get("run_attempt") != 1:
            print(f"Run {run_id} changed attempt, leaving it alone.")
        elif run.get("status") == "completed":
            print(f"Run {run_id} final result: {run['conclusion']}")
        else:
            print(f"::warning::Run {run_id} still {run.get('status')}, cancellation unconfirmed")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--apply", action="store_true")
    args = parser.parse_args()
    event = os.getenv("GITHUB_EVENT_NAME")
    target = os.getenv("CLOSED_PR")
    if args.apply:
        if (os.getenv("GITHUB_REPOSITORY") != REPOSITORY
                or event not in ("schedule", "pull_request")):
            parser.error("apply requires the trusted TOR cleanup workflow")
        if event == "pull_request":
            with open(os.environ["GITHUB_EVENT_PATH"], encoding="utf-8") as payload:
                data = json.load(payload)
            pr = data.get("pull_request") or {}
            head = pr.get("head") or {}
            if (data.get("action") != "closed" or not target or int(target) != data.get("number")
                    or (head.get("repo") or {}).get("full_name") != REPOSITORY):
                parser.error("missing same-repository closed PR identity")
            # Schedules can be delayed. Reuse an existing merge event, without
            # starting another job or granting a branch-wide sweep on plain close.
            base = pr.get("base") or {}
            if (pr.get("merged") is True and base.get("ref") == "main"
                    and (base.get("repo") or {}).get("full_name") == REPOSITORY
                    and os.getenv("GITHUB_REF") == "refs/heads/main"):
                print(f"PR #{int(target)} merged into main, checking all closed PRs.")
                target = None
    api = GitHub()
    selected = cleanup(api, target=int(target) if target else None, apply=args.apply)
    if args.apply and not target:
        verify_sweep(api, selected)


if __name__ == "__main__":
    main()
