"""Conservative PR smoke planning. Full main/release evidence is unchanged."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import tomllib

ROOT = Path(__file__).resolve().parents[2]
SCOPE = ROOT / "fuzz/manifests/smoke-scope-v1.json"
REVIEWED = ("fuzz/src", "fuzz/fuzz_targets", "fuzz/Cargo.toml",
            "fuzz/manifests/targets-v1.json")


def target_names():
    data = tomllib.loads((ROOT / "fuzz/Cargo.toml").read_text())
    names = [row["name"] for row in data["bin"]]
    if not names or len(set(names)) != len(names) or any(
        not re.fullmatch(r"[a-z][a-z0-9_]*", name) for name in names
    ):
        raise ValueError("invalid fuzz target inventory")
    return names


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT)


def changed_paths(base, head):
    # The PR checkout must be the synthetic merge of the exact event parents.
    if not all(re.fullmatch(r"[0-9a-f]{40}", value) for value in (base, head)):
        raise ValueError("unknown PR identity")
    parents = git("show", "-s", "--format=%P", "HEAD").decode("ascii").split()
    if parents != [base, head]:
        raise ValueError("PR merge parents do not match event")
    return [p.decode("utf-8") for p in git(
        "diff", "--name-only", "--no-renames", "-z", base, "HEAD", "--"
    ).split(b"\0") if p]


def reviewed_blobs():
    result = {}
    for entry in git("ls-tree", "-r", "-z", "HEAD", "--", *REVIEWED).split(b"\0"):
        if not entry:
            continue
        meta, path = entry.split(b"\t", 1)
        mode, kind, sha = meta.decode("ascii").split()
        if kind != "blob" or mode not in ("100644", "100755"):
            raise ValueError("unexpected fuzz source entry")
        result[path.decode("utf-8")] = sha
    return result


def dependency_scopes(metadata, roots, names, root=ROOT):
    """Expand reviewed harness roots through Cargo's actual locked dependency graph."""
    if set(roots) != set(names):
        raise ValueError("unreviewed target")
    packages = {p["id"]: p for p in metadata["packages"]}
    graph = {n["id"]: n["dependencies"] for n in metadata["resolve"]["nodes"]}
    local = {}
    paths = {}
    for pid, p in packages.items():
        if p["source"] is not None:
            continue
        path = Path(p["manifest_path"]).resolve().parent.relative_to(root.resolve())
        if len(path.parts) == 2 and path.parts[0] == "crates":
            if p["name"] in local:
                raise ValueError("ambiguous local package")
            local[p["name"]] = pid
            paths[pid] = path.parts[1]
        elif path != Path("fuzz"):
            raise ValueError("unknown local package layout")
    result = {}
    for name in names:
        if not roots[name] or len(set(roots[name])) != len(roots[name]):
            raise ValueError("invalid reviewed roots")
        pending = [local[p] for p in roots[name]]
        visited = set()
        while pending:
            pid = pending.pop()
            if pid in visited:
                continue
            visited.add(pid)
            if pid not in packages:
                raise ValueError("unknown package")
            pending.extend(graph[pid])
        result[name] = {paths[pid] for pid in visited if pid in paths}
    return result


def coverage_path(path):
    return (path.startswith(("fuzz/", "tools/global_coverage_",
                             "tests/architecture/test_fuzz_",
                             "tests/architecture/test_global_coverage",
                             "docs/infra/fuzz-global-"))
            or path in (".github/workflows/tor-rust-fuzz.yml",
                        ".github/workflows/tor-global-coverage.yml",
                        ".github/workflows/tor-fuzz-campaign.yml",
                        ".github/workflows/tor-fuzz-mutation.yml",
                        "tests/architecture/test_rust_fuzz_wiring.py"))


def plan(names, paths, scopes, event, head_ref="", reviewed=True):
    def result(selected, coverage, reason):
        return {"targets": [n for n in names if n in selected],
                "coverage": coverage, "all_targets": set(selected) == set(names),
                "reason": reason}

    if event != "pull_request":
        return result(names, True, "main_or_manual")
    if paths is None:
        return result(names, True, "unknown_pr_diff")
    if head_ref.startswith("test/global-") or any(coverage_path(p) for p in paths):
        return result(names, True, "coverage_or_fuzz_infrastructure")
    if not reviewed or set(scopes) != set(names):
        return result(names, False, "unreviewed_dependency_scope")
    if not paths or any(p in ("Cargo.toml", "Cargo.lock") or
                       p.startswith("crates/contracts/") for p in paths):
        return result(names, False, "shared_contract_or_lock")
    selected = set()
    for path in paths:
        match = re.match(r"^crates/([^/]+)/", path)
        affected = {n for n in names if match and match[1] in scopes[n]}
        if affected:
            selected.update(affected)
        elif (path.startswith(("crates/web/", "docs/")) or
              path == "tools/check_ril_governance.py"):
            # Downstream web and documentation/route governance do not
            # select another pure-domain target; integration CI is unchanged.
            continue
        else:
            return result(names, False, "unknown_changed_path")
    if not selected:
        return result(names, False, "no_mapped_change")
    return result(selected, False, "affected_dependency_scope")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--metadata", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--targets", type=Path, required=True)
    args = parser.parse_args()
    names = target_names()
    event = os.environ.get("GITHUB_EVENT_NAME", "")
    paths = None
    scopes = {}
    reviewed = False
    if event == "pull_request":
        try:
            paths = changed_paths(os.environ.get("PR_BASE_SHA", ""),
                                  os.environ.get("PR_HEAD_SHA", ""))
        except (ValueError, UnicodeError, OSError, subprocess.SubprocessError):
            pass
        try:
            scope = json.loads(SCOPE.read_text())
            passports = json.loads((ROOT / REVIEWED[-1]).read_text())
            roots = scope["roots"]
            if scope["schema"] != "tor_fuzz_smoke_scope_v1" or set(roots) != set(names):
                raise ValueError("invalid scope inventory")
            for row in passports["targets"]:
                if row["owner"] not in roots[row["id"]]:
                    raise ValueError("unreviewed passport owner")
            if {r["id"] for r in passports["targets"]} != set(names):
                raise ValueError("unreviewed passport targets")
            if scope["reviewed_blobs"] != reviewed_blobs():
                raise ValueError("fuzz harness changed since scope review")
            scopes = dependency_scopes(json.loads(args.metadata.read_text()), roots, names)
            reviewed = True
        except (ValueError, KeyError, TypeError, OSError, subprocess.SubprocessError):
            pass
    selection = plan(names, paths, scopes, event, os.environ.get("GITHUB_HEAD_REF", ""), reviewed)
    selection["source_sha"] = git("rev-parse", "HEAD").decode("ascii").strip()
    selection["target_count"] = len(names)
    args.output.write_text(json.dumps(selection, sort_keys=True, indent=2) + "\n")
    args.targets.write_text("\n".join(selection["targets"]) + "\n")
    with open(os.environ["GITHUB_OUTPUT"], "a") as out:
        for key in ("coverage", "all_targets"):
            out.write(f"{key}={str(selection[key]).lower()}\n")
    print("FUZZ_SMOKE_PLAN " + json.dumps(selection, sort_keys=True))


if __name__ == "__main__":
    main()
