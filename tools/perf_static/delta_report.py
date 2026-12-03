"""PERF-STATIC-11a: validated direct-candidate multiset delta, advisory only."""
from collections import Counter, defaultdict
import hashlib
import json
import os
from pathlib import Path
import re
import sys

from context_report import contains, load_context, path_of, span, TESTS
from validate_ast import EXPECTED, load_scan, require

CATEGORIES = ("unclassified", "explicit_test", "iterator_once_per_entry")


def manifest(path, source):
    inputs = {}
    for line in path.read_text().splitlines():
        digest, name = line.split("  ", 1)
        parts = Path(name).parts
        require(re.fullmatch(r"[0-9a-f]{64}", digest) is not None, "invalid manifest hash")
        require(len(parts) >= 4 and parts[0] == "crates" and parts[2] == "src"
                and ".." not in parts and name.endswith(".rs"), "invalid input path")
        require(name not in inputs, "duplicate manifest path")
        file = source / name
        require(file.is_file() and not file.is_symlink(), "missing or linked source")
        data = file.read_bytes()
        require(hashlib.sha256(data).hexdigest() == digest, "source changed")
        inputs[name] = data
    require(bool(inputs), "empty snapshot")
    actual = {p.relative_to(source).as_posix() for p in source.rglob("*.rs") if p.is_file()}
    require(actual == set(inputs), "manifest does not cover snapshot")
    return inputs


def candidates(raw, context, inputs):
    tests = defaultdict(list)
    headers = set()
    for row in context:
        if row["ruleId"] in TESTS:
            tests[path_of(row)].append(row)
        elif row["ruleId"] == "tor-for-iterator-sqlx":
            headers.add((path_of(row), *span(row)))

    groups = defaultdict(list)
    for row in raw:
        path = path_of(row)
        start, end = span(row)
        data = inputs[path]
        require(end <= len(data), "match outside source bytes")
        match = data[start:end]
        # Check the AST report corresponds to this exact immutable input.
        require(match.decode("utf-8") == row.get("text"), "match text differs from source")
        rule = row["ruleId"]
        category = "unclassified"
        if any(contains(scope, row) for scope in tests[path]):
            category = "explicit_test"
        elif rule == "tor-sqlx-query-in-loop" and (path, start, end) in headers:
            category = "iterator_once_per_entry"
        key = (rule, path, category, hashlib.sha256(match).hexdigest())
        groups[key].append({
            "rule": rule, "file": path, "category": category,
            "match_sha256": key[-1], "line": data.count(b"\n", 0, start) + 1,
            "start": start, "end": end,
        })
    for matches in groups.values():
        matches.sort(key=lambda hit: hit["start"])
    return groups


def compare(before, after):
    """Match multiplicity, not absolute offsets. Unmatched locations are indicative."""
    added, removed = [], []
    unchanged = 0
    for key in sorted(before.keys() | after.keys()):
        old, new = before.get(key, []), after.get(key, [])
        common = min(len(old), len(new))
        unchanged += common
        added.extend(new[common:])
        removed.extend(old[common:])
    count = lambda rows: dict(sorted(Counter(r["category"] for r in rows).items()))
    return {
        "base_findings": sum(map(len, before.values())),
        "candidate_findings": sum(map(len, after.values())),
        "unchanged": unchanged,
        "introduced": len(added),
        "removed": len(removed),
        "introduced_by_category": count(added),
        "removed_by_category": count(removed),
        "by_rule": {
            rule: {"introduced": sum(r["rule"] == rule for r in added),
                   "removed": sum(r["rule"] == rule for r in removed)}
            for rule in EXPECTED
        },
        "introduced_locations": added,
        "removed_locations": removed,
    }


def scan(root, label, context_label, manifest_name, source_name):
    report = root / "report"
    inputs = manifest(report / manifest_name, root / source_name)
    load_scan(report, label, set(inputs))
    context = load_context(report, context_label, set(inputs))
    raw = json.loads((report / f"{label}.stdout").read_text())
    return candidates(raw, context, inputs)


def main():
    root = Path(sys.argv[1])
    report = root / "report"
    base, head = os.environ["BASE_SHA"], os.environ["SCAN_SHA"]
    require(all(re.fullmatch(r"[0-9a-f]{40}", x) for x in (base, head)),
            "invalid revision")
    require((report / "delta-revisions.txt").read_text() ==
            f"base={base}\ncandidate={head}\n", "revision evidence mismatch")
    before = scan(root, "ast-base", "ast-context-base", "base-input.sha256", "base-src")
    after = scan(root, "ast-tor", "ast-context", "input.sha256", "src")
    result = {"status": "ADVISORY_DELTA", "base": base, "candidate": head,
              **compare(before, after)}
    require(result["unchanged"] + result["introduced"] == result["candidate_findings"],
            "candidate accounting mismatch")
    require(result["unchanged"] + result["removed"] == result["base_findings"],
            "base accounting mismatch")
    (report / "delta.json").write_text(json.dumps(result, indent=2) + "\n")
    summary = {k: v for k, v in result.items() if not k.endswith("_locations")}
    (report / "delta-summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(json.dumps(summary, indent=2))
    with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as out:
        out.write("\n### PERF-STATIC-11a — advisory structural delta\n\n")
        out.write(f"Base: {base}; candidate: {head}\n\n")
        out.write(f"Unchanged: {result['unchanged']}; introduced: {result['introduced']}; "
                  f"removed: {result['removed']}\n\n")
        out.write("| Rule | Introduced | Removed |\n|---|---:|---:|\n")
        for rule, counts in result["by_rule"].items():
            out.write(f"| {rule} | {counts['introduced']} | {counts['removed']} |\n")
        out.write("\nLocations and context categories are in delta.json. "
                  "Candidates are not proven defects or blocking findings.\n")


if __name__ == "__main__":
    main()
