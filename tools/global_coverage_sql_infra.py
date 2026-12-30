#!/usr/bin/env python3
"""GLOBAL-05A: exact-source SQL application and infrastructure syntax evidence.

No SQL execution, production contact, code imports, deployment or new tests.
The existing migration acceptance owns execution; this report validates its
successful apply-call ledgers. Syntax checks never imply runtime coverage.
"""
import argparse
import ast
from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess

from global_coverage_inventory import ROOT, inventory

MIGRATION = re.compile(r"migrations/[0-9]{12}_[a-z0-9_]+\.sql")
LANES = ("fresh", "upgrade")
CATEGORIES = {"sql_migration", "operator", "tooling", "ci", "test_infrastructure"}


def in_scope(row):
    return (
        row["category"] in CATEGORIES
        or row["path"].endswith(".sql")
        or row["path"].split("/")[0] in {"scripts", "deploy"}
    )


def source_bytes(root, row):
    file = root / row["path"]
    if (
        row["mode"] not in {"100644", "100755"}
        or not file.is_file()
        or file.resolve() != file
        or not file.is_relative_to(root)
    ):
        raise ValueError("nonregular or escaping evidence source: " + row["path"])
    data = file.read_bytes()
    blob = hashlib.sha1(
        b"blob " + str(len(data)).encode("ascii") + b"\0" + data,
        usedforsecurity=False,
    ).hexdigest()
    if blob != row["blob"]:
        raise ValueError("changed evidence source: " + row["path"])
    return data


def syntax_evidence(path, data):
    suffix = Path(path).suffix
    if suffix == ".py":
        try:
            ast.parse(data, filename=path)
        except (SyntaxError, ValueError):
            return "syntax_failed", "python_ast"
        return "syntax_checked", "python_ast"
    if suffix == ".sh":
        lines = data.splitlines()
        first = lines[0] if lines else b""
        if first in {b"#!/bin/bash", b"#!/usr/bin/bash", b"#!/usr/bin/env bash"}:
            command = ["bash", "--noprofile", "--norc", "-n"]
            checker = "bash_parse"
        elif first in {b"#!/bin/sh", b"#!/usr/bin/sh", b"#!/usr/bin/env sh"}:
            command = ["sh", "-n"]
            checker = "sh_parse"
        else:
            return "not_measured", "shell_mode_unresolved"
    elif suffix in {".cjs", ".mjs"}:
        command = ["node", "--check", "--input-type=" + (
            "module" if suffix == ".mjs" else "commonjs"
        )]
        checker = "node_parse"
    else:
        return "not_measured", None
    try:
        # Parse stdin without running the script or loading repository modules.
        # Strip BASH_ENV, NODE_OPTIONS and other execution-affecting variables.
        result = subprocess.run(
            command, input=data, capture_output=True, timeout=10,
            env={"PATH": os.environ.get("PATH", os.defpath), "LC_ALL": "C"},
            check=False,
        )
    except FileNotFoundError:
        return "checker_unavailable", checker
    except subprocess.TimeoutExpired:
        return "checker_timeout", checker
    return ("syntax_checked" if result.returncode == 0 else "syntax_failed"), checker


def build_report(inv, root, ledgers, check_syntax=syntax_evidence):
    root = root.resolve()
    selected = [row for row in inv["files"] if in_scope(row)]
    if len({row["path"] for row in selected}) != len(selected):
        raise ValueError("duplicate inventory paths")
    expected = sorted(
        row["path"] for row in selected if row["category"] == "sql_migration"
        and row["path"].endswith(".sql")
    )
    if not expected or any(not MIGRATION.fullmatch(p) for p in expected):
        raise ValueError("invalid tracked migration tree")
    if len({Path(p).name[:12] for p in expected}) != len(expected):
        raise ValueError("duplicate migration versions")
    if set(ledgers) != set(LANES):
        raise ValueError("missing migration lane")
    for lane in LANES:
        if ledgers[lane] != expected:
            raise ValueError("incomplete, duplicate, reordered or unknown migration: " + lane)
    migration_paths = set(expected)
    files = []
    for row in sorted(selected, key=lambda x: x["path"]):
        path = row["path"]
        result = {k: row[k] for k in ("path", "blob", "category")}
        if row["mode"] not in {"100644", "100755"}:
            if path in migration_paths:
                raise ValueError("nonregular migration: " + path)
            result.update(status="not_measured", checker=None, reason="nonregular_tracked_path")
            files.append(result)
            continue
        data = source_bytes(root, row)
        if path in migration_paths:
            result.update(status="applied_both_lanes", fresh=True, upgrade=True)
        elif path.endswith(".sql"):
            result.update(status="not_measured", checker=None, reason="sql_outside_migration_tree")
        else:
            status, checker = check_syntax(path, data)
            result.update(status=status, checker=checker)
        files.append(result)
    return {
        "schema": "tor_global_sql_infra_v1",
        "source_sha": inv["source_sha"],
        "summary": {
            "scoped_paths": len(files),
            "tracked_migrations": len(expected),
            "fresh_applied": len(ledgers["fresh"]),
            "upgrade_applied": len(ledgers["upgrade"]),
            "file_states": dict(sorted(Counter(r["status"] for r in files).items())),
        },
        "limitations": [
            "Application receipt means existing fresh and upgrade psql batches succeeded.",
            "It is not SQL statement, routine, branch, trigger or invariant coverage.",
            "Only Python and explicitly identified shell/Node modes receive syntax evidence.",
            "Syntax acceptance is not execution or functional verification.",
            "Other scoped paths remain explicit review gaps; no mixed-language percentage.",
        ],
        "files": files,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ledger-dir", required=True, type=Path)
    args = parser.parse_args()
    directory = args.ledger_dir
    if (
        os.environ.get("GITHUB_ACTIONS") != "true"
        or not os.environ.get("RUNNER_TEMP")
        or directory != Path(os.environ["RUNNER_TEMP"]) / "global-sql-infra"
        or directory.resolve() != directory
        or not directory.is_dir()
    ):
        raise ValueError("SQL evidence requires the fresh isolated CI directory")
    subprocess.run(["git", "diff", "--quiet", "HEAD", "--"], cwd=ROOT, check=True)
    inv = inventory()
    if inv["source_sha"] != os.environ.get("GITHUB_SHA"):
        raise ValueError("checkout identity mismatch")
    ledgers = {}
    for lane in LANES:
        path = directory / ("tor_migrations_" + lane + ".applied")
        if not path.is_file() or path.is_symlink() or path.stat().st_size > 1_000_000:
            raise ValueError("missing or unsafe application receipt: " + lane)
        ledgers[lane] = path.read_text(encoding="utf-8").splitlines()
    report = build_report(inv, ROOT, ledgers)
    with (directory / "report.json").open("x", encoding="utf-8") as output:
        json.dump(report, output, ensure_ascii=False, indent=2)
        output.write("\n")
    print("GLOBAL_SQL_INFRA_EVIDENCE " + json.dumps(report["summary"], sort_keys=True))


if __name__ == "__main__":
    main()
