#!/usr/bin/env python3
"""GLOBAL-06A: exact-checkout union, profile completeness and gap accounting."""
import argparse
import json
from pathlib import Path
import subprocess

from global_coverage_inventory import ROOT, inventory
from global_coverage_report import combine, fuzz_evidence, metric_total
from global_coverage_other import browser_union, sql_evidence

ORDINARY = ("tests:default", "tests:s3")
RUNTIME = (
    "tests:postgres:foundation", "tests:postgres:reading", "tests:postgres:commerce",
    "tests:minio:storage", "tests:minio:cover", "tests:minio:paid",
    "tests:minio:free", "tests:minio:import",
)
TEST_PROFILES = set(ORDINARY + RUNTIME)
BROWSER_PROFILES = {"visual", "reader-browser"}


def profile_metrics(reports):
    """Keep function, region and branch metrics isolated by build/target."""
    result = {}
    for report in reports:
        metrics = {}
        for name in ("functions", "regions", "branches"):
            present = []
            for row in report["files"].values():
                item = (row.get("llvm_metrics") or {}).get(name)
                if item is None:
                    continue
                count, covered = item["count"], item["covered"]
                if type(count) is not int or type(covered) is not int or not 0 <= covered <= count:
                    raise ValueError("invalid per-profile LLVM metric")
                present.append(item)
            metrics[name] = {
                "measured_files": len(present),
                "mapped_files_without_metric": len(report["files"]) - len(present),
                "total": metric_total(
                    sum(row["count"] for row in present),
                    sum(row["covered"] for row in present),
                ) if present else None,
            }
        result[report["profile"]] = metrics
    return result


def line_delta(test_union, full_union):
    tests = {row["path"]: row for row in test_union["files"]}
    by_crate = {}
    for row in full_union["files"]:
        test = tests[row["path"]]
        test_hits = set(test["covered_lines"])
        test_lines = test_hits | set(test["uncovered_lines"])
        new_hits = set(row["covered_lines"]) - test_hits
        new_lines = (set(row["covered_lines"]) | set(row["uncovered_lines"])) - test_lines
        counts = by_crate.setdefault(row["crate"], {
            "additional_executable_lines": 0,
            "additional_executed_lines": 0,
            "additional_hits_on_test_mapped_lines": 0,
        })
        counts["additional_executable_lines"] += len(new_lines)
        counts["additional_executed_lines"] += len(new_hits)
        counts["additional_hits_on_test_mapped_lines"] += len(new_hits & test_lines)
    keys = ("additional_executable_lines", "additional_executed_lines",
            "additional_hits_on_test_mapped_lines")
    return {"totals": {key: sum(row[key] for row in by_crate.values()) for key in keys},
            "by_crate": dict(sorted(by_crate.items()))}


def gap_queue(result):
    rows = result["files"]
    return {
        "unmapped_files": [row["path"] for row in rows if row["status"] == "unmapped"],
        "mapped_without_executable_lines": [
            row["path"] for row in rows if row["status"] == "mapped_no_lines"
        ],
        "mapped_line_gaps": sorted(
            [{"path": row["path"], "crate": row["crate"],
              "uncovered_lines": len(row["uncovered_lines"]),
              "mapped_lines": row["lines"]["count"],
              "source_kind": row["source_kind"]}
             for row in rows if row["uncovered_lines"]],
            key=lambda row: (-row["uncovered_lines"], row["path"]),
        ),
    }


def build_report(inv, tests, fuzz, expected_fuzz, browsers, sql, root, allow_partial=False):
    test_names = {row["profile"] for row in tests}
    fuzz_names = {row["profile"] for row in fuzz}
    expected_fuzz = {"fuzz:" + name for name in expected_fuzz}
    if not expected_fuzz or not tests:
        raise ValueError("missing target registry or test evidence")
    if len(test_names) != len(tests) or not test_names <= TEST_PROFILES:
        raise ValueError("duplicate or unknown test profile")
    if len(fuzz_names) != len(fuzz) or not fuzz_names <= expected_fuzz:
        raise ValueError("duplicate or unknown fuzz profile")
    if not set(browsers) <= BROWSER_PROFILES:
        raise ValueError("unknown browser profile")
    missing = {
        "tests": sorted(TEST_PROFILES - test_names),
        "fuzz": sorted(expected_fuzz - fuzz_names),
        "browser": sorted(BROWSER_PROFILES - set(browsers)),
        "sql_infra": sql is None,
    }
    complete = not any(missing.values())
    if not complete and not allow_partial:
        raise ValueError("incomplete exact-checkout evidence: " + json.dumps(missing, sort_keys=True))
    ordinary = [row for row in tests if row["profile"] in ORDINARY]
    runtime = [row for row in tests if row["profile"] in RUNTIME]
    all_tests = combine(inv, tests, "all_tests")
    fuzz_union = combine(inv, fuzz, "libfuzzer") if fuzz else None
    combined = combine(inv, tests + fuzz, "combined") if fuzz else None
    return {
        "schema": "tor_global_evidence_join_v1",
        "source_sha": inv["source_sha"],
        "evidence_complete": complete,
        "missing_profiles": missing,
        "rust": {
            "ordinary_tests": combine(inv, ordinary, "ordinary_tests") if ordinary else None,
            "runtime_tests": combine(inv, runtime, "runtime_tests") if runtime else None,
            "all_tests": all_tests,
            "libfuzzer": fuzz_union,
            "combined": combined,
            "fuzz_increment": line_delta(all_tests, combined) if combined else None,
            "per_profile_llvm_metrics": profile_metrics(tests + fuzz),
            "gaps": gap_queue(combined if combined else all_tests),
        },
        "browser": browser_union(inv, browsers, root) if browsers else None,
        "sql_infra": sql_evidence(inv, sql) if sql is not None else None,
        "limitations": [
            "Evidence completeness means inputs present, not full project test coverage.",
            "Only mapped Rust executable lines are unioned, including embedded test code.",
            "Functions, regions and branches remain separate per-profile LLVM counts.",
            "Browser UTF-16 ranges, SQL application and syntax checks are not Rust line metrics.",
            "No mixed-language percentage or inferred execution of unresolved paths.",
            "Supply artifacts only from successful CI jobs on this exact checkout; offline collection does not authenticate CI run status.",
        ],
    }


def read_json(path):
    if not path.is_file() or path.is_symlink() or path.stat().st_size > 64 * 1024 * 1024:
        raise ValueError("missing, unsafe or oversized report: " + str(path))
    return json.loads(path.read_text(encoding="utf-8"))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--test-report", type=Path, action="append", required=True)
    parser.add_argument("--fuzz-report", type=Path)
    parser.add_argument("--browser-visual", type=Path)
    parser.add_argument("--browser-reader", type=Path)
    parser.add_argument("--sql-report", type=Path)
    parser.add_argument("--allow-partial", action="store_true")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    subprocess.run(["git", "diff", "--quiet", "HEAD", "--"], cwd=ROOT, check=True)
    inv = inventory()
    manifest = read_json(ROOT / "fuzz/manifests/targets-v1.json")
    expected = [row["id"] for row in manifest["targets"]]
    if len(expected) != len(set(expected)):
        raise ValueError("duplicate target registry")
    tests = [read_json(path) for path in args.test_report]
    fuzz = fuzz_evidence(args.fuzz_report, inv) if args.fuzz_report else []
    browsers = {name: read_json(path) for name, path in (
        ("visual", args.browser_visual), ("reader-browser", args.browser_reader),
    ) if path is not None}
    sql = read_json(args.sql_report) if args.sql_report else None
    report = build_report(inv, tests, fuzz, expected, browsers, sql, ROOT, args.allow_partial)
    with args.output.open("x", encoding="utf-8") as output:
        json.dump(report, output, ensure_ascii=False, indent=2)
        output.write("\n")
    print("GLOBAL_EVIDENCE_JOIN " + json.dumps({
        "source_sha": report["source_sha"],
        "evidence_complete": report["evidence_complete"],
        "missing_profiles": report["missing_profiles"],
        "test_totals": report["rust"]["all_tests"]["totals"],
        "combined_totals": report["rust"]["combined"]["totals"] if fuzz else None,
        "fuzz_increment": report["rust"]["fuzz_increment"]["totals"] if fuzz else None,
    }, sort_keys=True))


if __name__ == "__main__":
    main()
