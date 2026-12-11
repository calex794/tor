#!/usr/bin/env python3
"""Lossless tracked-file inventory; no test/coverage claims from filenames."""
from collections import Counter
import json
from pathlib import Path
import subprocess
import tomllib

ROOT = Path(__file__).resolve().parents[1]


def git(root, *args):
    return subprocess.check_output(["git", "-C", str(root), *args])


def classify(path):
    parts = Path(path).parts
    top = parts[0]
    if top == "crates":
        if len(parts) >= 4 and parts[2] == "src" and path.endswith(".rs"):
            return "rust_src"
        if len(parts) >= 3 and parts[2] == "tests":
            return "crate_test"
        if len(parts) >= 3 and parts[2] in {"examples", "benches"}:
            return "crate_example_or_bench"
        if len(parts) >= 3 and parts[2] in {"assets", "templates"}:
            return "browser_or_template"
        return "crate_other"
    return {
        "migrations": "sql_migration", "ops": "operator", "tools": "tooling",
        "tests": "test_infrastructure", "fuzz": "test_infrastructure",
        ".github": "ci",
    }.get(top, "repository_other")


def named_test(path):
    parts = Path(path).parts
    return "tests" in parts or parts[-1] == "tests.rs" or parts[-1].endswith("_tests.rs")


def inventory(root=ROOT):
    root = root.resolve()
    workspace = tomllib.loads((root / "Cargo.toml").read_text())["workspace"]["members"]
    if len(workspace) != len(set(workspace)) or any(
        len(Path(path).parts) != 2 or not path.startswith("crates/") for path in workspace
    ):
        raise ValueError("workspace must explicitly register every crate")
    packages = {Path(path).name for path in workspace}
    owners = tomllib.loads((root / "architecture/modules.toml").read_text())["features"]
    owners = {**owners, "contracts": "shared-contracts", "web": "interface/integration"}
    if not packages <= owners.keys():
        raise ValueError("unregistered crate ownership")
    rows = []
    seen = set()
    for entry in git(root, "ls-files", "--stage", "-z").decode("utf-8").split("\0"):
        if not entry:
            continue
        meta, path = entry.split("\t", 1)
        mode, blob, stage = meta.split()
        if stage != "0" or path in seen:
            raise ValueError("unmerged or duplicate tracked path")
        seen.add(path)
        parts = Path(path).parts
        category = classify(path)
        crate = parts[1] if parts[0] == "crates" and len(parts) >= 3 else None
        if crate is not None and crate not in packages:
            raise ValueError("unregistered crate path: " + path)
        row = {
            "path": path, "blob": blob, "mode": mode, "category": category,
            "crate": crate, "owner": owners.get(crate),
        }
        if category == "rust_src":
            if mode not in {"100644", "100755"}:
                raise ValueError("nonregular Rust source: " + path)
            row["source_kind"] = "test_named_review" if named_test(path) else "mixed_or_production_review"
        rows.append(row)
    rows.sort(key=lambda row: row["path"])
    rust = [row for row in rows if row["category"] == "rust_src"]
    if set(row["crate"] for row in rust) != packages:
        raise ValueError("workspace crate missing source rows")
    return {
        "schema": "tor_global_inventory_v1",
        "source_sha": git(root, "rev-parse", "HEAD").decode().strip(),
        "summary": {
            "tracked_paths": len(rows),
            "workspace_crates": len(packages),
            "by_category": dict(sorted(Counter(row["category"] for row in rows).items())),
            "rust_source_by_crate": dict(sorted(Counter(row["crate"] for row in rust).items())),
            "test_named_rust_source": sum(row["source_kind"] == "test_named_review" for row in rust),
            "registered_without_workspace_crate": sorted(set(owners) - packages),
        },
        "limitations": [
            "All tracked paths are accounted for; classification is not runtime reachability.",
            "Rust src includes inline and standalone test code. No production-only line denominator yet.",
            "Named-test status is a review hint, not an exclusion.",
            "Non-Rust paths require their own test/coverage evidence; no aggregate language-mixed percentage.",
        ],
        "files": rows,
    }


if __name__ == "__main__":
    print(json.dumps(inventory(), indent=2, ensure_ascii=False))
