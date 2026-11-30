"""Validate independent AST pilot output; findings are advisory candidates."""
from collections import Counter
import json
import os
from pathlib import Path
import re
import sys

EXPECTED = {
    "tor-sqlx-query-in-loop": 2,
    "tor-s3-awaited-in-loop": 2,
    "tor-tokio-spawn-in-loop": 1,
    "tor-unbounded-mpsc": 1,
    "tor-blocking-std-in-async": 2,
    "tor-http-s3-client-in-async": 4,
    "tor-sync-lock-like-in-async": 2,
    "tor-spawn-blocking-in-loop": 2,
    "tor-begin-awaited-in-loop": 1,
}


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def load_scan(report, label, inputs):
    trace = (report / f"{label}.stderr").read_text()
    files = re.findall(r"scannedFileCount=(\d+),skippedFileCount=(\d+)", trace)
    rules = re.findall(r"effectiveRuleCount=(\d+),skippedRuleCount=(\d+)", trace)
    require(files == [(str(len(inputs)), "0")], f"{label}: file coverage {files}")
    require(rules == [(str(len(EXPECTED)), "0")], f"{label}: rule coverage {rules}")
    # Do not silently accept errors or warnings outside the expected trace.
    require(all(line.startswith("sg: ") for line in trace.splitlines() if line.strip()),
            f"{label}: unexpected stderr")
    rows = json.loads((report / f"{label}.stdout").read_text())
    require(isinstance(rows, list), f"{label}: invalid JSON shape")
    counts = Counter()
    seen = set()
    for row in rows:
        require(isinstance(row, dict), f"{label}: malformed result")
        rule = row.get("ruleId")
        require(rule in EXPECTED and row.get("severity") == "warning",
                f"{label}: unexpected rule or severity")
        path = row.get("file")
        require(isinstance(path, str), f"{label}: missing file")
        path = path.removeprefix("/src/").removeprefix("./")
        require(path in inputs, f"{label}: finding outside snapshot")
        location = row.get("range", {}).get("byteOffset", {})
        start, end = location.get("start"), location.get("end")
        require(type(start) is int and type(end) is int and 0 <= start < end,
                f"{label}: invalid byte range")
        key = (rule, path, start, end)
        require(key not in seen, f"{label}: duplicate finding")
        seen.add(key)
        counts[rule] += 1
    return counts


def main():
    report = Path(sys.argv[1])
    inputs = {line.split("  ", 1)[1]
              for line in (report / "input.sha256").read_text().splitlines()}
    require(bool(inputs), "empty snapshot")
    positive = load_scan(report, "ast-positive", {"positive.rs"})
    negative = load_scan(report, "ast-negative", {"negative.rs"})
    require(dict(positive) == EXPECTED, f"positive controls: {dict(positive)}")
    require(not negative, f"negative controls: {dict(negative)}")
    counts = load_scan(report, "ast-tor", inputs)
    summary = {
        "commit": os.environ["SCAN_SHA"],
        "version": os.environ["AST_VERSION"],
        "input_files": len(inputs),
        "rules": len(EXPECTED),
        "positive_controls": sum(positive.values()),
        "negative_findings": sum(negative.values()),
        "candidates": sum(counts.values()),
        "by_rule": {rule: counts[rule] for rule in EXPECTED},
        "status": "ADVISORY_FINDINGS" if counts else "NO_FINDINGS",
    }
    rendered = json.dumps(summary, indent=2)
    (report / "ast-summary.json").write_text(rendered + "\n")
    print(rendered)
    with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as out:
        out.write("\n### PERF-STATIC-02 — structural candidates, not proven defects\n\n")
        out.write(f"Input files: {len(inputs)}; positive controls: {sum(positive.values())}; "
                  f"negative findings: {sum(negative.values())}\n\n")
        out.write("| Rule | Candidates |\n|---|---:|\n")
        for rule, count in summary["by_rule"].items():
            out.write(f"| {rule} | {count} |\n")


if __name__ == "__main__":
    main()
