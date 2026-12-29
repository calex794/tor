#!/usr/bin/env python3
"""Read-only inventory of tracked TOR names; never print environment values.

The guarded production contract is exact. Source discovery is lexical: it
finds switch-shaped names and other TOR identifiers, not proven env reads.
Runtime references, tests, ops, CI and documentation are kept distinct.
"""
import argparse
import ast
from collections import defaultdict
import json
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parents[1]
CATALOG = "docs/contracts/runtime-switches-v2.json"
GUARD = "ops/go-live-postgres-vps.sh"
NAME = re.compile(r"TOR_[A-Z][A-Z0-9_]*\Z")
SWITCH = re.compile(r"_(?:ENABLED|DISABLED|READY|MODE|ONLY|REQUIRED|CAPTURE_REGISTRATION)\Z")


def guard_booleans(root):
    source = (root / GUARD).read_text(encoding="utf-8")
    guard = source.split("# TOR_RUNTIME_ENV_GUARD_BEGIN\n", 1)[1].split(
        "# TOR_RUNTIME_ENV_GUARD_END", 1
    )[0]
    python = guard.split("<<'PY'\n", 1)[1].split("\nPY\n", 1)[0]
    assignments = {}
    for statement in ast.parse(python).body:
        if isinstance(statement, ast.Assign) and len(statement.targets) == 1:
            target = statement.targets[0]
            if isinstance(target, ast.Name) and target.id in {
                "flags", "seo_ready", "chapter_seo_worker", "chapter_seo_ready"
            }:
                assignments[target.id] = ast.literal_eval(statement.value)
    return assignments["flags"] | {
        assignments[key] for key in ("seo_ready", "chapter_seo_worker", "chapter_seo_ready")
    }


def catalog(root):
    data = json.loads((root / CATALOG).read_text(encoding="utf-8"))
    actual = guard_booleans(root)
    documented = set(data["boolean"])
    if actual != documented:
        raise ValueError(f"VPS guard inventory mismatch: missing={sorted(actual - documented)} "
                         f"stale={sorted(documented - actual)}")
    if any(not NAME.fullmatch(name) or not item["reason"] or not item["disposition"]
           for name, item in data["boolean"].items()):
        raise ValueError("invalid boolean switch catalog")
    retired = set(data.get("retired_runtime_switches", {}))
    reviewed = set(data.get("reviewed_outside_guard", {}))
    if (retired & actual) or (reviewed & actual) or (retired & reviewed):
        raise ValueError("retired/outside-guard switch classification overlaps live guard")
    for item in data.get("retired_runtime_switches", {}).values():
        if not (root / item["contract"]).is_file() or not (root / item["witness"]).is_file():
            raise ValueError("missing retirement evidence")
    for name, item in data.get("reviewed_outside_guard", {}).items():
        if name not in (root / item["source"]).read_text(encoding="utf-8"):
            raise ValueError(f"reviewed switch source changed: {name}")
    return data


def source_kind(path):
    if path.startswith("docs/"):
        return "documentation"
    if path.startswith(".github/"):
        return "ci"
    if (path.startswith("tests/") or "/tests/" in path
            or path.startswith("fuzz/") or path.startswith("tools/test_")):
        return "tests"
    if path.startswith(("ops/", "tools/")):
        return "operations"
    if path.startswith("crates/") and path.endswith(".rs"):
        return "rust_source"
    return "other"


def parse_matches(output):
    result = defaultdict(lambda: defaultdict(set))
    for line in output.splitlines():
        # git grep -n -o prints path:line:matched-name, never the line value.
        path, line_number, name = line.rsplit(":", 2)
        if not line_number.isdigit() or not NAME.fullmatch(name):
            raise ValueError("invalid grep match")
        result[name][source_kind(path)].add(f"{path}:{line_number}")
    return {
        name: {kind: sorted(locations) for kind, locations in sorted(kinds.items())}
        for name, kinds in sorted(result.items())
    }


def discover(root):
    found = subprocess.run(
        ["git", "-c", "core.quotepath=false", "grep", "-n", "-I", "-o", "-E",
         "TOR_[A-Z][A-Z0-9_]*", "--", "crates", "ops", "tools", "tests",
         "fuzz", ".github", "docs", "Cargo.toml"],
        cwd=root, capture_output=True, text=True, check=False,
    )
    if found.returncode not in (0, 1):
        raise RuntimeError("git grep inventory failed")
    return parse_matches(found.stdout)


def report(root):
    data = catalog(root)
    refs = discover(root)
    booleans = data["boolean"]
    retired = data.get("retired_runtime_switches", {})
    reviewed = data.get("reviewed_outside_guard", {})
    known = (set(booleans) | set(data["fixed_service"]) | set(data["modes"])
             | set(retired) | set(reviewed))
    aliases = [name for name, item in booleans.items()
               if item["disposition"] == "legacy_alias"]
    candidates = sorted(name for name, locations in refs.items()
                        if name not in known and SWITCH.search(name)
                        and "rust_source" in locations)
    return {
        "guarded_booleans": len(booleans),
        "canonical_booleans_excluding_legacy_aliases": len(booleans) - len(aliases),
        "legacy_aliases": sorted(aliases),
        "fixed_service": data["fixed_service"],
        "modes": data["modes"],
        "guarded_dispositions": booleans,
        "retired_runtime_switches": retired,
        "reviewed_outside_guard": reviewed,
        "distinct_tor_names": len(refs),
        "additional_rust_switch_shaped_names": candidates,
        "references": refs,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--json", action="store_true", help="include all source locations")
    args = parser.parse_args()
    data = report(ROOT)
    if args.json:
        print(json.dumps(data, indent=2, ensure_ascii=False))
    else:
        for key in ("guarded_booleans", "canonical_booleans_excluding_legacy_aliases",
                    "legacy_aliases", "distinct_tor_names"):
            print(f"{key}={data[key]}")
        print("Retired collection switches (do not enable):")
        for name in sorted(data["retired_runtime_switches"]):
            print(name)
        print("Reviewed active switches outside VPS guard:")
        for name, item in sorted(data["reviewed_outside_guard"].items()):
            print(f"{name}: {item['disposition']}")
        print("Additional switch-shaped Rust names (review individually):")
        for name in data["additional_rust_switch_shaped_names"]:
            print(name)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
