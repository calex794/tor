"""I-07/I-08: prune only unchanged, directly merged TOR branches.

Source patterns: Akula branch-hygiene, NOQ branch-hygiene and RAR2 branch-gc.
No destructive API calls: Git's exact leases protect refs against concurrent pushes.
"""
import argparse
from collections import Counter, defaultdict
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

REPO = "calex794/tor"
MAIN = "main"
BATCH = 50
LIMIT = 2000
SHA = re.compile(r"[0-9a-f]{40}")


def reserved(name):
    return name in {MAIN, "master", "gh-pages", "release", "releases"} or name.startswith(
        ("release/", "releases/", "upstream/")
    )


def same_repo(side):
    return (side.get("repo") or {}).get("full_name") == REPO


def open_refs(pulls):
    refs = set()
    for pr in pulls:
        if pr["state"] != "open":
            continue
        if same_repo(pr["base"]):
            refs.add(pr["base"]["ref"])
        if same_repo(pr["head"]):
            refs.add(pr["head"]["ref"])
    return refs


def plan(branches, pulls, ancestor):
    """Classify without mutating refs. Missing merge evidence always holds a branch."""
    live = open_refs(pulls)
    history = defaultdict(list)
    for pr in pulls:
        if same_repo(pr["head"]):
            history[pr["head"]["ref"]].append(pr)
    candidates, held = [], []
    for branch in branches:
        name, tip = branch["name"], branch["commit"]["sha"]
        prs = history[name]
        exact = [p for p in prs if p["head"]["sha"] == tip]
        merged = [p for p in exact if p["state"] == "closed" and p.get("merged_at")]
        direct = [p for p in merged if same_repo(p["base"]) and p["base"]["ref"] == MAIN]
        if reserved(name) or branch["protected"]:
            reason = "protected_or_reserved"
        elif name in live:
            reason = "open_pr_head_or_base"
        elif not SHA.fullmatch(tip):
            reason = "invalid_sha"
        else:
            proof = next((p for p in direct if SHA.fullmatch(p.get("merge_commit_sha") or "")
                          and ancestor(p["merge_commit_sha"])), None)
            if proof:
                candidates.append({"name": name, "sha": tip, "pr": proof["number"],
                                   "merge_sha": proof["merge_commit_sha"]})
                continue
            if direct:
                reason = "merge_not_proven_in_main"
            elif merged:
                reason = "intermediate_merge"
            elif exact:
                reason = "closed_unmerged"
            elif prs:
                reason = "head_changed"
            else:
                reason = "no_matching_pr"
        held.append({"name": name, "sha": tip, "reason": reason})
    return candidates, held


def gh_pages(endpoint, **filters):
    query = "&".join([f"{key}={value}" for key, value in filters.items()] + ["per_page=100"])
    result = subprocess.run(
        ["gh", "api", "--paginate", "--slurp", f"repos/{REPO}/{endpoint}?{query}"],
        check=True, capture_output=True, text=True, timeout=300,
    )
    pages = json.loads(result.stdout)
    if not isinstance(pages, list) or not all(isinstance(page, list) for page in pages):
        raise RuntimeError("Unexpected paginated GitHub response")
    return [entry for page in pages for entry in page]


class Git:
    def __init__(self, cwd):
        self.cwd = cwd

    def command(self, *args, check=True, timeout=120):
        return subprocess.run(
            ["git", "-c", "credential.helper=", "-c", "credential.helper=!gh auth git-credential",
             *args], cwd=self.cwd, check=check, capture_output=True, text=True, timeout=timeout,
        )

    def refresh_main(self):
        self.command("fetch", "--filter=blob:none", "--no-tags", "origin",
                     f"refs/heads/{MAIN}:refs/remotes/origin/{MAIN}", timeout=600)
        return self.command("rev-parse", f"refs/remotes/origin/{MAIN}").stdout.strip()

    def ancestor(self, sha, main):
        return self.command("merge-base", "--is-ancestor", sha, main, check=False).returncode == 0

    def remote_heads(self):
        rows = self.command("ls-remote", "--heads", "origin").stdout.splitlines()
        return {ref.removeprefix("refs/heads/"): sha
                for sha, ref in (row.split("\t", 1) for row in rows)}

    def delete(self, batch):
        """One atomic push: no unconditional REST DELETE and no force without a lease."""
        args = ["push", "--porcelain", "--atomic"]
        for entry in batch:
            ref = f"refs/heads/{entry['name']}"
            args.append(f"--force-with-lease={ref}:{entry['sha']}")
        args.append("origin")
        args.extend(f":refs/heads/{entry['name']}" for entry in batch)
        return self.command(*args, check=False, timeout=180)


def recheck(batch, live, protected, heads):
    ready, skipped = [], []
    for entry in batch:
        name = entry["name"]
        if reserved(name) or name in protected:
            reason = "protected_or_reserved"
        elif name in live:
            reason = "new_open_pr_head_or_base"
        elif name not in heads:
            reason = "already_absent"
        elif heads[name] != entry["sha"]:
            reason = "head_changed"
        else:
            ready.append(entry)
            continue
        skipped.append({**entry, "reason": reason})
    return ready, skipped


def save_report(path, report):
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_suffix(".tmp")
    temporary.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    temporary.replace(path)


def run(mode, path):
    report = {"schema": "tor.branch-hygiene.v1", "mode": mode, "candidates": [],
              "held": [], "deleted": [], "skipped": [], "error": None}
    try:
        # Inventory is read-only. The runner fetches only main's commit history.
        with tempfile.TemporaryDirectory(prefix="tor-branch-hygiene-") as directory:
            git = Git(directory)
            git.command("init", "--bare", "-q")
            git.command("remote", "add", "origin", f"https://github.com/{REPO}.git")
            main = git.refresh_main()
            report["main_sha"] = main
            branches = gh_pages("branches")
            pulls = gh_pages("pulls", state="all", sort="created", direction="asc")
            # A fresh open snapshot also covers changes during historical pagination.
            pulls += gh_pages("pulls", state="open")
            proof_cache = {}

            def ancestor(sha):
                if sha not in proof_cache:
                    proof_cache[sha] = git.ancestor(sha, main)
                return proof_cache[sha]

            candidates, held = plan(branches, pulls, ancestor)
            report["candidates"], report["held"] = candidates, held
            report["deferred_by_limit"] = max(0, len(candidates) - LIMIT) if mode == "prune" else 0
            save_report(path, report)
            if mode != "prune":
                return report
            for offset in range(0, min(len(candidates), LIMIT), BATCH):
                batch = candidates[offset:min(offset + BATCH, LIMIT)]
                live = open_refs(gh_pages("pulls", state="open"))
                protected = {b["name"] for b in gh_pages("branches", protected="true")}
                heads = git.remote_heads()
                if heads.get(MAIN) != main:
                    newer = git.refresh_main()
                    if not git.ancestor(main, newer):
                        raise RuntimeError("Main history changed; stopping")
                    main = newer
                ready, skipped = recheck(batch, live, protected, heads)
                report["skipped"].extend(skipped)
                if ready:
                    result = git.delete(ready)
                    if result.returncode:
                        # Atomic pushes reject all refs when a lease is stale.
                        # Never retry with force or REST deletion. Next sweep re-plans.
                        raise RuntimeError(f"Atomic batch rejected: {result.stderr[-2000:]}")
                    report["deleted"].extend(ready)
                save_report(path, report)
                print(f"Processed {offset + len(batch)}/{min(len(candidates), LIMIT)}; "
                      f"deleted={len(report['deleted'])}", flush=True)
            return report
    except Exception as exc:
        report["error"] = str(exc)
        raise
    finally:
        save_report(path, report)
        counts = Counter(entry["reason"] for entry in report["held"])
        lines = ["## TOR branch hygiene", f"- Mode: {mode}",
                 f"- Candidates: {len(report['candidates'])}",
                 f"- Deleted: {len(report['deleted'])}", f"- Skipped: {len(report['skipped'])}",
                 f"- Held: {len(report['held'])}",
                 *[f"  - {reason}: {count}" for reason, count in sorted(counts.items())],
                 f"- Error: {'yes' if report['error'] else 'no'}"]
        print("\n".join(lines))
        if os.getenv("GITHUB_STEP_SUMMARY"):
            with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as summary:
                summary.write("\n".join(lines) + "\n")


def trusted_apply(env):
    return (env.get("GITHUB_REPOSITORY") == REPO and env.get("GITHUB_REF") == "refs/heads/main"
            and env.get("GITHUB_EVENT_NAME") in {"push", "schedule", "workflow_dispatch"})


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--mode", choices=("audit", "prune"), default="audit")
    parser.add_argument("--report", type=Path, required=True)
    args = parser.parse_args()
    if args.mode == "prune" and not trusted_apply(os.environ):
        parser.error("prune requires a trusted TOR main workflow")
    run(args.mode, args.report)


if __name__ == "__main__":
    main()
