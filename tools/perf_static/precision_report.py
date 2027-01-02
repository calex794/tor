"""Classify raw cargo-perf findings without removing or overriding them."""
from collections import Counter, defaultdict
import json
import os
from pathlib import Path
import re
import sys

from context_report import TESTS, load_context, path_of, span
from delta_report import manifest
from validate_ast import load_scan as load_structural, require

RULES = {"tor-precision-sqlx-constructor", "tor-precision-bind-call"}
ASYNC = "async-block-in-async"
CATEGORIES = ("sqlx_builder_bind", "explicit_std_candidate", "unresolved_async",
              "other_candidate")


def source_match(row, data):
    start, end = span(row)
    require(end <= len(data) and data[start:end].decode("utf-8") == row.get("text"),
            "precision source span differs from snapshot")
    return start, end


def load_precision(report, label, inputs):
    trace = (report / f"{label}.stderr").read_text()
    require(re.findall(r"scannedFileCount=(\d+),skippedFileCount=(\d+)", trace)
            == [(str(len(inputs)), "0")], f"{label}: file coverage")
    require(re.findall(r"effectiveRuleCount=(\d+),skippedRuleCount=(\d+)", trace)
            == [(str(len(RULES)), "0")], f"{label}: rule coverage")
    require(all(line.startswith("sg: ") for line in trace.splitlines() if line.strip()),
            f"{label}: unexpected stderr")
    rows = json.loads((report / f"{label}.stdout").read_text())
    require(isinstance(rows, list), "invalid precision report")
    seen = set()
    for row in rows:
        path = path_of(row)
        require(path in inputs and row["ruleId"] in RULES
                and row["severity"] == "warning", "invalid precision finding")
        key = (row["ruleId"], path, *source_match(row, inputs[path]))
        require(key not in seen, "duplicate precision match")
        seen.add(key)
    return rows


def skip_trivia(data, offset):
    """Skip Rust whitespace and comments, including nested block comments."""
    while offset < len(data):
        if data[offset:offset + 1].isspace():
            offset += 1
        elif data.startswith(b"//", offset):
            newline = data.find(b"\n", offset + 2)
            offset = len(data) if newline == -1 else newline + 1
        elif data.startswith(b"/*", offset):
            offset += 2
            depth = 1
            while offset < len(data) and depth:
                if data.startswith(b"/*", offset):
                    depth += 1
                    offset += 2
                elif data.startswith(b"*/", offset):
                    depth -= 1
                    offset += 2
                else:
                    offset += 1
            if depth:
                return None
        else:
            break
    return offset


def bind_method_offset(data):
    """Return the method token after the exact AST receiver, not in trivia."""
    dot = skip_trivia(data, 0)
    if dot is None or data[dot:dot + 1] != b".":
        return None
    method = skip_trivia(data, dot + 1)
    if method is None or not data.startswith(b"bind", method):
        return None
    args = skip_trivia(data, method + 4)
    if args is None or data[args:args + 1] != b"(":
        return None
    return method


def bind_evidence(rows, inputs):
    """Only direct receivers rooted at explicit query constructors qualify.

    A call through fetch_one, await, a variable, alias or another method is
    deliberately unresolved. No regex search for sqlx elsewhere in the line.
    """
    known = defaultdict(set)
    calls = []
    for row in rows:
        path = path_of(row)
        start, end = source_match(row, inputs[path])
        if row["ruleId"] == "tor-precision-sqlx-constructor":
            known[path].add((start, end))
        else:
            receiver = row["metaVariables"]["single"]["RECEIVER"]
            a, b = source_match(receiver, inputs[path])
            require(start <= a < b < end, "receiver outside call")
            calls.append((path, start, end, a, b))

    evidence = {}
    # Inner calls first; a chain can grow only one exact receiver at a time.
    for path, start, end, a, b in sorted(calls, key=lambda x: (x[0], x[2] - x[1], x[1])):
        if (a, b) not in known[path] or a != start:
            continue
        suffix = inputs[path][b:end]
        offset = bind_method_offset(suffix)
        if offset is None:
            continue
        method = b + offset
        require((path, method) not in evidence, "duplicate bind location")
        evidence[path, method] = {
            "rule": "tor-precision-bind-call", "start": start, "end": end,
            "receiver_start": a, "receiver_end": b,
        }
        known[path].add((start, end))
    return evidence


def std_evidence(rows, inputs):
    evidence = {}
    for row in rows:
        if row["ruleId"] != "tor-blocking-std-in-async":
            continue
        path = path_of(row)
        start, end = source_match(row, inputs[path])
        # cargo-perf uses the first path segment span, not the entire call.
        match = re.match(rb"(?:\s*::\s*)?(std)\s*::", inputs[path][start:end])
        require(match is not None, "unexpected std call shape")
        key = (path, start + match.start(1))
        require(key not in evidence, "duplicate std location")
        evidence[key] = {"rule": row["ruleId"], "start": start, "end": end}
    return evidence


def line_offset(data, line, column):
    # proc_macro2 Span::start(): one-based line, zero-based UTF-8 character
    # column. Convert to bytes before comparing ast-grep's byte ranges.
    if type(line) is not int or type(column) is not int or line < 1 or column < 0:
        return None
    lines = data.split(b"\n")
    if line > len(lines):
        return None
    text = lines[line - 1].decode("utf-8")
    if column > len(text):
        return None
    return sum(len(value) + 1 for value in lines[:line - 1]) + len(
        text[:column].encode("utf-8"))


def classify(raw, precision, structural, context, inputs):
    binds = bind_evidence(precision, inputs)
    std = std_evidence(structural, inputs)
    tests = defaultdict(list)
    for row in context:
        if row["ruleId"] in TESTS:
            path = path_of(row)
            tests[path].append(source_match(row, inputs[path]))

    findings = []
    for index, row in enumerate(raw):
        path = row["file_path"].removeprefix("/src/").removeprefix("./")
        require(path in inputs, "raw finding outside snapshot")
        line, column = row["line"], row.get("column")
        offset = line_offset(inputs[path], line, column)
        key = (path, offset)
        scope = ("explicit_test" if offset is not None
                 and any(a <= offset < b for a, b in tests[path])
                 else "unclassified")
        category = "other_candidate"
        evidence = None
        name = None
        if row["rule_id"] == ASYNC:
            match = re.match(r"Blocking call \x60([A-Za-z_][A-Za-z_0-9]*)\x60 inside async function\.",
                             row["message"])
            name = match.group(1) if match else None
            if name == "bind" and key in binds:
                category, evidence = "sqlx_builder_bind", binds[key]
            elif name is not None and key in std:
                category, evidence = "explicit_std_candidate", std[key]
            else:
                category = "unresolved_async"
        findings.append({
            "raw_index": index, "rule": row["rule_id"], "severity": row["severity"],
            "file": path, "line": line, "column": column,
            "method": name, "category": category, "scope": scope, "evidence": evidence,
        })

    require(len(findings) == len(raw), "raw diagnostic accounting mismatch")
    counts = Counter(hit["category"] for hit in findings)
    async_methods = defaultdict(Counter)
    for hit in findings:
        if hit["rule"] == ASYNC:
            async_methods[hit["method"] or "(unknown)"][hit["category"]] += 1
    return {
        "raw_findings": len(raw), "classified_findings": len(findings),
        "by_category": {key: counts[key] for key in CATEGORIES},
        "by_scope": dict(sorted(Counter(hit["scope"] for hit in findings).items())),
        "async_by_method": {key: dict(sorted(values.items()))
                            for key, values in sorted(async_methods.items())},
        "findings": findings,
    }


def raw_scan(report, label):
    require(not (report / f"{label}.stderr").read_text().strip(),
            f"{label}: unexpected analyzer stderr")
    rows = json.loads((report / f"{label}.stdout").read_text())
    require(isinstance(rows, list), "invalid raw report")
    return rows


def structural_scan(report, label, inputs):
    load_structural(report, label, set(inputs))
    return json.loads((report / f"{label}.stdout").read_text())


def check_control(result, data):
    expected = Counter()
    for line, text in enumerate(data.decode("utf-8").splitlines(), 1):
        match = re.search(r"// precision:([a-z_]+)$", text)
        if match:
            expected[line, match.group(1)] += 1
    actual = Counter((hit["line"], hit["category"]) for hit in result["findings"]
                     if hit["rule"] == ASYNC)
    require(bool(expected) and actual == expected,
            f"precision control mismatch: expected {expected}, got {actual}")


def main():
    root = Path(sys.argv[1])
    report = root / "report"
    control = {"precision.rs": (root / "canary/precision.rs").read_bytes()}
    control_result = classify(
        raw_scan(report, "canary"),
        load_precision(report, "ast-precision-control", control),
        structural_scan(report, "ast-precision-std-control", control), [], control)
    check_control(control_result, control["precision.rs"])
    (report / "precision-control.json").write_text(json.dumps(control_result, indent=2) + "\n")
    inputs = manifest(report / "input.sha256", root / "src")
    result = classify(
        raw_scan(report, "tor"), load_precision(report, "ast-precision", inputs),
        structural_scan(report, "ast-tor", inputs),
        load_context(report, "ast-context", set(inputs)), inputs)
    (report / "precision-findings.json").write_text(json.dumps(result, indent=2) + "\n")
    summary = {key: value for key, value in result.items() if key != "findings"}
    summary["commit"] = os.environ["SCAN_SHA"]
    summary["status"] = "ADVISORY_CLASSIFIED"
    summary["control"] = "PASS"
    rendered = json.dumps(summary, indent=2)
    (report / "precision-summary.json").write_text(rendered + "\n")
    print(rendered)
    with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as out:
        out.write("\n### PERF-STATIC-20 — raw findings classified, not suppressed\n\n")
        out.write("| Category | Findings |\n|---|---:|\n")
        for key, count in summary["by_category"].items():
            out.write(f"| {key} | {count} |\n")
        out.write("\nSQLx builder evidence is syntactic, not type resolution. "
                  "Unresolved warnings remain in the report. "
                  "See precision-findings.json and the unchanged tor.stdout.\n")


if __name__ == "__main__":
    main()
