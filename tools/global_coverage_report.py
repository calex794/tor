#!/usr/bin/env python3
"""Exact-file/line union across compatible test and fuzz reports."""
import argparse
from collections import Counter, defaultdict
import json
from pathlib import Path

from global_coverage_inventory import ROOT, inventory

METRICS = ("functions", "regions", "lines", "branches")


def source_path(raw, root, allowed):
    root = root.resolve()
    filename = Path(raw)
    candidates = [filename] if filename.is_absolute() else [root / filename, root / "fuzz" / filename]
    matches = set()
    for candidate in candidates:
        resolved = candidate.resolve()
        if resolved.is_relative_to(root):
            relative = resolved.relative_to(root).as_posix()
            if relative in allowed and resolved.is_file():
                matches.add(relative)
    if len(matches) > 1:
        raise ValueError("ambiguous source path")
    return next(iter(matches), None)


def parse_lcov(text, root, allowed, alias_details=None):
    """Union distinct source spellings; reject repeated records/lines per spelling."""
    result = {}
    raw_names = set()
    aliases = defaultdict(list)
    current = None
    record = None
    opened = False
    for line in text.splitlines():
        if line.startswith("SF:"):
            if opened:
                raise ValueError("nested LCOV record")
            opened = True
            raw = line[3:]
            current = source_path(raw, root, allowed)
            record = {}
            if current is not None:
                if raw in raw_names:
                    raise ValueError("duplicate raw LCOV source: " + raw)
                raw_names.add(raw)
                aliases[current].append(raw)
        elif line.startswith("DA:") and current is not None:
            number, count, *_ = line[3:].split(",")
            number, count = int(number), int(count)
            if number <= 0 or count < 0 or number in record:
                raise ValueError("invalid or duplicate LCOV line")
            record[number] = count
        elif line == "end_of_record":
            if not opened:
                raise ValueError("LCOV end without source")
            if current is not None:
                merged = result.setdefault(current, {})
                for number, count in record.items():
                    merged[number] = max(merged.get(number, 0), count)
            opened = False
            current = None
            record = None
    if opened or not result:
        raise ValueError("incomplete or empty owned LCOV")
    if alias_details is not None:
        alias_details.update({path: sorted(names) for path, names in aliases.items()
                              if len(names) > 1})
    return result


def line_rows(mapped):
    return {
        path: {"executable": sorted(lines), "covered": sorted(n for n, count in lines.items() if count > 0)}
        for path, lines in sorted(mapped.items())
    }


def llvm_summary(export, root, allowed, alias_details=None):
    if export.get("type") != "llvm.coverage.json.export" or len(export.get("data", [])) != 1:
        raise ValueError("invalid LLVM export")
    groups = defaultdict(list)
    seen = set()
    for entry in export["data"][0]["files"]:
        raw = entry["filename"]
        path = source_path(raw, root, allowed)
        if path is None:
            continue
        if raw in seen:
            raise ValueError("duplicate raw LLVM source: " + raw)
        seen.add(raw)
        metrics = {}
        for metric in METRICS:
            if metric not in entry["summary"]:
                if metric == "branches":
                    continue
                raise ValueError("missing LLVM metric: " + metric)
            data = entry["summary"][metric]
            n, hit = data["count"], data["covered"]
            if type(n) is not int or type(hit) is not int or not 0 <= hit <= n:
                raise ValueError("invalid LLVM metric")
            metrics[metric] = {"count": n, "covered": hit}
        groups[path].append({"filename": raw, "metrics": metrics})
    if not groups:
        raise ValueError("no owned LLVM source")
    result = {}
    for path, records in groups.items():
        # Raw aliases can have different functions/regions. Counts are not
        # identity sets: never sum or guess a combined non-line denominator.
        result[path] = records[0]["metrics"] if len(records) == 1 else None
        if alias_details is not None and len(records) > 1:
            alias_details[path] = sorted(records, key=lambda row: row["filename"])
    return result


def metric_total(count, covered):
    return {"count": count, "covered": covered,
            "percent": round(100 * covered / count, 3) if count else None}


def make_evidence(inv, profile, mapped, metrics=None, provenance=None):
    rows = {row["path"]: row for row in inv["files"] if row["category"] == "rust_src"}
    if not mapped or not set(mapped) <= rows.keys():
        raise ValueError("coverage outside inventory")
    return {
        "schema": "tor_global_line_evidence_v1", "source_sha": inv["source_sha"],
        "profile": profile, "provenance": provenance or {},
        "files": {
            path: {"blob": rows[path]["blob"], **value,
                   "llvm_metrics": (metrics or {}).get(path)}
            for path, value in mapped.items()
        },
    }


def combine(inv, reports, kind):
    expected = {r["path"]: r for r in inv["files"] if r["category"] == "rust_src"}
    all_files = {}
    profiles = set()
    for report in reports:
        if report["schema"] != "tor_global_line_evidence_v1" or report["source_sha"] != inv["source_sha"]:
            raise ValueError("incompatible coverage source SHA")
        if report["profile"] in profiles or not report["files"]:
            raise ValueError("duplicate or empty evidence profile")
        profiles.add(report["profile"])
        for path, row in report["files"].items():
            if path not in expected or row["blob"] != expected[path]["blob"]:
                raise ValueError("stale or foreign covered source: " + path)
            raw, hit = row["executable"], row["covered"]
            if any(type(n) is not int or n <= 0 for n in raw + hit):
                raise ValueError("invalid line identity")
            lines, covered = set(raw), set(hit)
            if len(lines) != len(raw) or len(covered) != len(hit) or not covered <= lines:
                raise ValueError("invalid line evidence")
            record = all_files.setdefault(path, {"lines": set(), "covered": set(), "profiles": []})
            record["lines"].update(lines)
            record["covered"].update(covered)
            record["profiles"].append(report["profile"])
    rows = []
    for path, meta in sorted(expected.items()):
        data = all_files.get(path)
        row = {
            "path": path, "crate": meta["crate"], "source_kind": meta["source_kind"],
            "status": "unmapped" if data is None else "mapped_no_lines" if not data["lines"] else
                      "mapped_uncovered" if not data["covered"] else "mapped_executed",
            "lines": metric_total(len(data["lines"]), len(data["covered"])) if data is not None else None,
            "covered_lines": sorted(data["covered"]) if data is not None else [],
            "uncovered_lines": sorted(data["lines"] - data["covered"]) if data is not None else [],
            "profiles": sorted(data["profiles"]) if data is not None else [],
        }
        rows.append(row)

    def totals(items):
        states = Counter(row["status"] for row in items)
        mapped = [row["lines"] for row in items if row["lines"] is not None]
        return {
            "source_files": len(items), "file_states": dict(sorted(states.items())),
            "mapped_line_coverage": metric_total(sum(x["count"] for x in mapped),
                                                 sum(x["covered"] for x in mapped)),
        }
    by_crate = defaultdict(list)
    for row in rows:
        by_crate[row["crate"]].append(row)
    return {
        "kind": kind, "profiles": sorted(profiles), "totals": totals(rows),
        "by_crate": {crate: totals(items) for crate, items in sorted(by_crate.items())},
        "files": rows,
    }


def fuzz_evidence(directory, inv, root=ROOT):
    report = json.loads((directory / "report.json").read_text())
    if report["schema"] != "tor_fuzz_source_coverage_v1" or report["source_sha"] != inv["source_sha"]:
        raise ValueError("fuzz report is not from this exact source SHA")
    names = [row["target"] for row in report["targets"]]
    registry = json.loads((root / "fuzz/manifests/targets-v1.json").read_text())
    if len(names) != len(set(names)) or set(names) != {row["id"] for row in registry["targets"]}:
        raise ValueError("incomplete fuzz report")
    allowed = {r["path"] for r in inv["files"] if r["category"] == "rust_src"}
    results = []
    for row in report["targets"]:
        name = row["target"]
        mapped = parse_lcov((directory / (name + ".lcov")).read_text(), root, allowed)
        if set(mapped) != {item["path"] for item in row["owned_files"]}:
            raise ValueError("fuzz LCOV/JSON file mismatch")
        results.append(make_evidence(inv, "fuzz:" + name, line_rows(mapped),
                                     {item["path"]: item["metrics"] for item in row["owned_files"]},
                                     {"workflow_run_id": report["workflow_run_id"]}))
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--test-report", type=Path, action="append", required=True)
    parser.add_argument("--fuzz-report", type=Path)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    inv = inventory()
    tests = [json.loads(path.read_text()) for path in args.test_report]
    if any(not report["profile"].startswith("tests:") for report in tests):
        raise ValueError("not a test evidence profile")
    fuzz = fuzz_evidence(args.fuzz_report, inv) if args.fuzz_report else []
    result = {
        "schema": "tor_global_coverage_v1", "source_sha": inv["source_sha"],
        "inventory_summary": inv["summary"],
        "ordinary_tests": combine(inv, tests, "ordinary_tests"),
        "libfuzzer": combine(inv, fuzz, "libfuzzer") if fuzz else None,
        "combined": combine(inv, tests + fuzz, "combined") if fuzz else None,
        "limitations": inv["limitations"] + [
            "Exact source line union, not sum of coverage percentages.",
            "Only LLVM-mapped executable lines form the percentage denominator; unmapped files remain explicit.",
            "Functions/regions remain per-build LLVM metrics; do not sum overlapping profiles.",
            "Distinct LLVM source spellings are united by exact tracked path and line identity; aliased non-line metrics remain separate.",
            "Ignored, external-service and other runtime scenarios require additional evidence.",
            "No fuzz result means not measured, not zero coverage.",
        ],
    }
    args.output.write_text(json.dumps(result, indent=2, ensure_ascii=False) + "\n")
    print("GLOBAL_COVERAGE " + json.dumps({
        "source_sha": result["source_sha"],
        "ordinary_tests": result["ordinary_tests"]["totals"],
        "libfuzzer": result["libfuzzer"]["totals"] if fuzz else None,
        "combined": result["combined"]["totals"] if fuzz else None,
    }, sort_keys=True))


if __name__ == "__main__":
    main()
