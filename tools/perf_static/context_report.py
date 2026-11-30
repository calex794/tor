"""Group direct findings and join effectful definitions by name."""
from collections import Counter, defaultdict
import json
import os
from pathlib import Path
import re
import sys

EXPECTED = {
    "tor-for-iterator-sqlx": 1,
    "tor-test-module": 1,
    "tor-test-function": 1,
    "tor-effect-sqlx-function": 3,
    "tor-effect-s3-function": 1,
    "tor-awaited-loop-call": 4,
}
EFFECTS = {"tor-effect-sqlx-function": "sqlx", "tor-effect-s3-function": "storage"}
TESTS = {"tor-test-module", "tor-test-function"}
DIRECT = {"tor-sqlx-query-in-loop", "tor-s3-awaited-in-loop"}


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def path_of(row):
    return row["file"].removeprefix("/src/").removeprefix("./")


def span(row):
    offset = row["range"]["byteOffset"]
    start, end = offset["start"], offset["end"]
    require(type(start) is int and type(end) is int and 0 <= start < end,
            "invalid source span")
    return start, end


def location(row):
    return {"file": path_of(row), "line": row["range"]["start"]["line"] + 1,
            "start": span(row)[0], "end": span(row)[1]}


def contains(outer, inner):
    a, b = span(outer)
    c, d = span(inner)
    return path_of(outer) == path_of(inner) and a <= c and d <= b


def load_context(report, label, inputs):
    trace = (report / f"{label}.stderr").read_text()
    require(re.findall(r"scannedFileCount=(\d+),skippedFileCount=(\d+)", trace)
            == [(str(len(inputs)), "0")], f"{label}: file coverage")
    require(re.findall(r"effectiveRuleCount=(\d+),skippedRuleCount=(\d+)", trace)
            == [(str(len(EXPECTED)), "0")], f"{label}: rule coverage")
    require(all(line.startswith("sg: ") for line in trace.splitlines() if line.strip()),
            f"{label}: unexpected stderr")
    rows = json.loads((report / f"{label}.stdout").read_text())
    require(isinstance(rows, list), "invalid report")
    seen = set()
    for row in rows:
        rule = row["ruleId"]
        require(rule in EXPECTED and row["severity"] == "warning", "unknown rule")
        require(path_of(row) in inputs, "outside source snapshot")
        key = (rule, path_of(row), *span(row))
        require(key not in seen, "duplicate match")
        seen.add(key)
    return rows


def secondary(row):
    return [label for label in row.get("labels", []) if label.get("style") == "secondary"]


def loop_label(row):
    matches = [label for label in secondary(row)
               if re.match(r"\s*(?:for|while|loop)\b", label["text"])]
    require(bool(matches), "missing loop context")
    return min(matches, key=lambda label: span(label)[1] - span(label)[0])


def definition_name(row):
    names = [label["text"] for label in secondary(row)
             if re.fullmatch(r"(?:r#)?[A-Za-z_][A-Za-z_0-9]*", label["text"])]
    require(len(names) == 1, "missing or ambiguous definition name label")
    return names[0]


def awaited_name(row):
    labels = [label for label in secondary(row)
              if span(label)[0] == span(row)[0] and span(label)[1] < span(row)[1]]
    require(len(labels) == 1, "missing or ambiguous awaited function label")
    raw = labels[0]["text"].strip()
    match = re.search(r"(?:^|[.:]\s*)((?:r#)?[A-Za-z_][A-Za-z_0-9]*)"
                      r"(?:\s*::\s*<.*>)?\s*$", raw, flags=re.S)
    return match.group(1) if match else None


def analyze(raw, context):
    tests = defaultdict(list)
    headers = set()
    for row in context:
        if row["ruleId"] in TESTS:
            tests[path_of(row)].append(row)
        elif row["ruleId"] == "tor-for-iterator-sqlx":
            headers.add((path_of(row), *span(row)))

    def is_test(row):
        return any(contains(scope, row) for scope in tests[path_of(row)])

    groups = {}
    counts = Counter()
    direct_spans = defaultdict(list)
    for row in raw:
        if row["ruleId"] not in DIRECT:
            continue
        direct_spans[path_of(row)].append(row)
        loop = loop_label(row)
        key = (row["ruleId"], path_of(row), *span(loop))
        entry = groups.setdefault(key, {
            "rule": row["ruleId"], "file": path_of(row),
            "loop_line": loop["range"]["start"]["line"] + 1,
            "loop_start": span(loop)[0], "loop_end": span(loop)[1],
            "findings": [],
        })
        category = ("explicit_test" if is_test(row) else
                    "iterator_once_per_entry" if (path_of(row), *span(row)) in headers else
                    "unclassified")
        counts[category] += 1
        entry["findings"].append({**location(row), "category": category})

    catalog = defaultdict(dict)
    for row in context:
        if row["ruleId"] not in EFFECTS or is_test(row):
            continue
        name = definition_name(row)
        key = (path_of(row), *span(row))
        record = catalog[name].setdefault(key, {**location(row), "effects": []})
        record["effects"].append(EFFECTS[row["ruleId"]])

    candidates = []
    awaited = Counter()
    for row in context:
        if row["ruleId"] != "tor-awaited-loop-call":
            continue
        awaited["all"] += 1
        if is_test(row):
            awaited["explicit_test"] += 1
            continue
        if any(contains(row, hit) or contains(hit, row)
               for hit in direct_spans[path_of(row)]):
            awaited["already_direct"] += 1
            continue
        name = awaited_name(row)
        if name not in catalog:
            awaited["no_catalog_match"] += 1
            continue
        matches = list(catalog[name].values())
        crate = path_of(row).split("/")[:2]
        same = [d for d in matches if d["file"].split("/")[:2] == crate]
        tier = ("unique_same_crate" if len(matches) == 1 and same else
                "unique_cross_crate" if len(matches) == 1 else "ambiguous_name")
        awaited[tier] += 1
        loop = loop_label(row)
        candidates.append({
            **location(row), "name": name, "tier": tier,
            "loop_line": loop["range"]["start"]["line"] + 1,
            "definitions": sorted(matches, key=lambda d: (d["file"], d["line"])),
        })
    return {
        "direct_counts": dict(sorted(counts.items())),
        "direct_loop_groups": sorted(groups.values(),
                                     key=lambda g: (g["file"], g["loop_line"], g["rule"])),
        "effect_names": len(catalog),
        "effect_definitions": sum(len(values) for values in catalog.values()),
        "awaited_counts": dict(sorted(awaited.items())),
        "indirect_candidates": sorted(candidates, key=lambda c: (c["file"], c["line"], c["name"])),
    }


def main():
    report = Path(sys.argv[1])
    inputs = {line.split("  ", 1)[1]
              for line in (report / "input.sha256").read_text().splitlines()}
    require(bool(inputs), "empty snapshot")
    control = load_context(report, "ast-context-control", {"context.rs"})
    counts = Counter(row["ruleId"] for row in control)
    require(dict(counts) == EXPECTED, f"context controls: {dict(counts)}")
    effects = {definition_name(row) for row in control if row["ruleId"] in EFFECTS}
    require(effects == {"fetch_book", "loop_calls", "read_object", "fake"},
            f"definition control mismatch: {effects}")
    verified = analyze([], control)
    require({c["name"] for c in verified["indirect_candidates"]}
            == {"fetch_book", "read_object"}, "indirect control mismatch")
    context = load_context(report, "ast-context", inputs)
    raw = json.loads((report / "ast-tor.stdout").read_text())
    result = analyze(raw, context)
    summary = {
        "commit": os.environ["SCAN_SHA"],
        "input_files": len(inputs),
        "context_rules": len(EXPECTED),
        "context_controls": len(control),
        "direct_counts": result["direct_counts"],
        "direct_loop_groups": len(result["direct_loop_groups"]),
        "effect_names": result["effect_names"],
        "effect_definitions": result["effect_definitions"],
        "awaited_counts": result["awaited_counts"],
        "indirect_candidates": len(result["indirect_candidates"]),
        "status": "ADVISORY_CONTEXT",
    }
    (report / "context-candidates.json").write_text(json.dumps(result, indent=2) + "\n")
    rendered = json.dumps(summary, indent=2)
    (report / "context-summary.json").write_text(rendered + "\n")
    print(rendered)
    with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as out:
        out.write("\n### PERF-STATIC-03 — lexical context, not resolved call graph\n\n")
        out.write(f"Direct groups: {summary['direct_loop_groups']}; "
                  f"indirect name candidates: {summary['indirect_candidates']}\n")


if __name__ == "__main__":
    main()
