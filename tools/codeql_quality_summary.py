"""Summarize CodeQL Rust SARIF without exposing source or finding locations."""
import argparse
from collections import Counter
import json
import math
import os
from pathlib import Path
import re
import subprocess

LEVELS = ("critical", "high", "medium", "low", "unknown")
RULE_ID = re.compile(r"rust/[a-z0-9][a-z0-9/-]{0,150}", re.ASCII)
VERSION = re.compile(r"[0-9]+\.[0-9]+\.[0-9]+(?:[-.][A-Za-z0-9.-]{1,40})?")
METRICS = {
    "extracted_without_errors": "NumberOfSuccessfullyExtractedFiles",
    "extracted_with_errors_or_warnings": "NumberOfFilesExtractedWithErrors",
}


class ReportError(ValueError):
    """Only fixed validation messages may enter CI output."""


def require(condition, reason):
    if not condition:
        raise ReportError(reason)


def severity(rule):
    value = rule.get("properties", {}).get("security-severity")
    try:
        score = float(value)
    except (TypeError, ValueError):
        return "unknown"
    if not math.isfinite(score) or not 0 < score <= 10:
        return "unknown"
    if score >= 9:
        return "critical"
    if score >= 7:
        return "high"
    if score >= 4:
        return "medium"
    return "low"


def safe_rule_id(value):
    require(isinstance(value, str) and RULE_ID.fullmatch(value),
            "Unexpected Rust rule identifier")
    return value


def summarize(document):
    require(document.get("version") == "2.1.0", "Unexpected SARIF version")
    runs = document.get("runs")
    require(isinstance(runs, list) and len(runs) == 1,
            "Expected one Rust SARIF run")
    run = runs[0]
    tool = run["tool"]
    driver = tool["driver"]
    require(driver["name"] in ("CodeQL", "CodeQL command-line toolchain"),
            "Unexpected SARIF driver")
    version = driver.get("semanticVersion") or driver.get("version")
    require(isinstance(version, str) and VERSION.fullmatch(version),
            "Invalid CodeQL version")
    rules = {}
    for component in [driver, *tool.get("extensions", [])]:
        for rule in component.get("rules", []):
            rid = safe_rule_id(rule.get("id"))
            score = severity(rule)
            if rid in rules:
                previous = rules[rid]
                require(previous == score or "unknown" in (previous, score),
                        "Conflicting rule severity")
                if score == "unknown":
                    score = previous
            rules[rid] = score
    require(rules, "Missing rule descriptors")
    results = run.get("results")
    require(isinstance(results, list), "Missing SARIF results array")
    counts = Counter()
    by_level = Counter()
    suppressed = 0
    nonfinding = 0
    for result in results:
        rule_id = result.get("ruleId")
        reference = result.get("rule", {}).get("id")
        require(reference is None or rule_id is None or reference == rule_id,
                "Conflicting result rule identifiers")
        rid = safe_rule_id(reference if rule_id is None else rule_id)
        require(rid in rules, "Result references an unknown rule")
        # A SARIF result is a raw report entry, not a deduplicated GitHub alert.
        # Do not silently drop suppressed or informational entries from totals.
        if result.get("suppressions"):
            suppressed += 1
        if result.get("kind", "fail") != "fail":
            nonfinding += 1
        counts[rid] += 1
        by_level[rules[rid]] += 1
    require(sum(counts.values()) == len(results), "Inconsistent raw result totals")
    diagnostic_levels = Counter()
    diagnostic_ids = Counter()
    invocations = run.get("invocations")
    require(invocations is None or isinstance(invocations, list),
            "Invalid SARIF invocations")
    for invocation in invocations or []:
        for key in ("toolExecutionNotifications", "toolConfigurationNotifications"):
            notifications = invocation.get(key, [])
            require(isinstance(notifications, list), "Invalid SARIF notifications")
            for notification in notifications:
                level = notification.get("level", "unknown")
                if level not in ("error", "warning", "note", "none"):
                    level = "unknown"
                diagnostic_levels[level] += 1
                rid = notification.get("descriptor", {}).get("id")
                # Only expose diagnostic identifiers from the Rust namespace.
                # Never emit diagnostic text, artifact URIs, or snippets.
                if not isinstance(rid, str) or not RULE_ID.fullmatch(rid):
                    rid = "other"
                diagnostic_ids[rid] += 1
    return {
        "codeql_version": version,
        "raw_results": len(results),
        "suppressed_raw_results": suppressed,
        "non_fail_kind_raw_results": nonfinding,
        "rule_descriptors": len(rules),
        "results_by_security_severity": {key: by_level[key] for key in LEVELS},
        "results_by_rule": [
            {"rule": rid, "security_severity": rules[rid], "raw_results": counts[rid]}
            for rid in sorted(rules)
        ],
        "sarif_notifications_present": invocations is not None,
        "notification_levels": dict(sorted(diagnostic_levels.items())),
        "notification_ids": dict(sorted(diagnostic_ids.items())),
    }


def scalar_bqrs(document):
    tuples = document["#select"]["tuples"]
    require(isinstance(tuples, list) and len(tuples) == 1 and
            isinstance(tuples[0], list) and len(tuples[0]) == 1 and
            type(tuples[0][0]) is int and tuples[0][0] >= 0,
            "Invalid scalar metric")
    return tuples[0][0]


def extraction_metrics(binary, databases):
    counts = {key: None for key in METRICS}
    status = {}
    try:
        database = Path(json.loads(databases)["rust"])
        require(database.is_absolute() and Path(binary).is_file(),
                "CodeQL database or CLI unavailable")
    except (ValueError, KeyError, TypeError, OSError):
        return counts, {key: "database_unavailable" for key in METRICS}
    for key, query in METRICS.items():
        bqrs = (database / "results/codeql/rust-queries/queries/summary"
                / (query + ".bqrs"))
        if not bqrs.is_file():
            status[key] = "metric_unavailable"
            continue
        try:
            process = subprocess.run(
                [binary, "bqrs", "decode", "--format=json", str(bqrs)],
                check=True, capture_output=True, timeout=60,
            )
            counts[key] = scalar_bqrs(json.loads(process.stdout))
            status[key] = "available"
        except (ValueError, KeyError, TypeError, OSError, subprocess.SubprocessError):
            # Diagnostics may be cleaned up by the action; do not invent zero.
            # Do not print CLI stderr: it can contain source paths or content.
            status[key] = "metric_decode_failed"
    return counts, status


def report(sarif_directory, sha, binary="", databases=""):
    require(re.fullmatch(r"[a-f0-9]{40}", sha), "Invalid audited revision")
    paths = sorted(sarif_directory.rglob("*.sarif"))
    require(len(paths) == 1 and paths[0].name == "rust.sarif",
            "Expected exactly one Rust SARIF file")
    data = summarize(json.loads(paths[0].read_text()))
    data["sha"] = sha
    data["extraction"], data["extraction_metric_status"] = extraction_metrics(
        binary, databases)
    errors = data["extraction"]["extracted_with_errors_or_warnings"]
    clean = data["extraction"]["extracted_without_errors"]
    if errors is None or clean is None:
        data["extraction_status"] = "unknown"
    elif errors:
        data["extraction_status"] = "reported_errors_or_warnings"
    elif clean:
        data["extraction_status"] = "no_reported_extraction_errors_or_warnings"
    else:
        data["extraction_status"] = "no_files_reported"
    return data


def write_summary(data, stream):
    stream.write("\n### CodeQL Rust — raw, untriaged SARIF inventory\n\n")
    stream.write(f"- Revision: {data['sha']}\n")
    stream.write(f"- CodeQL version: {data['codeql_version']}\n")
    stream.write(f"- Raw results: {data['raw_results']}\n")
    stream.write(f"- Extraction status: {data['extraction_status']}\n")
    for key, value in data["extraction"].items():
        stream.write(f"- {key}: {value if value is not None else 'unavailable'}\n")
    stream.write("\n| Security severity | Raw results |\n| --- | ---: |\n")
    for level, count in data["results_by_security_severity"].items():
        stream.write(f"| {level} | {count} |\n")
    stream.write("\n| Rule descriptor | Security severity | Raw results |\n| --- | --- | ---: |\n")
    for row in data["results_by_rule"]:
        stream.write(f"| {row['rule']} | {row['security_severity']} | {row['raw_results']} |\n")
    stream.write("\nCounts are not confirmed vulnerabilities or new PR alerts. "
                 "Zero results for a descriptor do not establish that its query ran "
                 "or that extraction was complete. Details remain in Code Scanning.\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("sarif_directory", type=Path)
    args = parser.parse_args()
    data = report(args.sarif_directory, os.environ["AUDIT_SHA"],
                  os.environ.get("CODEQL_BINARY", ""),
                  os.environ.get("CODEQL_DATABASES", ""))
    # Explicit allow-listed fields only, accessible via CI logs. Never upload
    # or echo original SARIF, DB, paths, lines, messages, fingerprints, flows.
    print("TOR_CODEQL_AGGREGATE " + json.dumps(data, sort_keys=True))
    with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as stream:
        write_summary(data, stream)


if __name__ == "__main__":
    try:
        main()
    except ReportError as exc:
        raise SystemExit(f"CodeQL aggregate incomplete: {exc}") from None
    except (ValueError, KeyError, TypeError, OSError, AttributeError) as exc:
        # Even parsing exceptions can include untrusted source data.
        raise SystemExit(f"CodeQL aggregate incomplete: {type(exc).__name__}") from None
