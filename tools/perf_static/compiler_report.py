"""Fail-closed evidence readers for the opt-in compiler performance pilot."""
import argparse
from collections import Counter
import json
from pathlib import Path
import re

LINTS = (
    "format_push_string", "redundant_clone", "large_futures",
    "large_stack_arrays", "large_types_passed_by_value",
    "trivially_copy_pass_by_ref", "unnecessary_box_returns", "naive_bytecount",
)
RAPX_KEYS = (
    "Functions checked", "Optimization findings", "Bounds checking",
    "Encoding", "Vec front operations", "Cloning",
)


def clippy_report(lines, metadata, packages, control=False):
    selected = {
        row["id"]: row["name"] for row in metadata["packages"]
        if row["name"] in packages
    }
    if sorted(selected.values()) != sorted(packages):
        raise ValueError("Selected Cargo package IDs are incomplete or ambiguous")
    seen = set()
    finished = []
    findings = []
    lint_codes = {"clippy::" + lint for lint in LINTS}
    for line in lines:
        if not line.strip():
            continue
        row = json.loads(line)
        reason = row["reason"]
        if reason == "build-finished":
            finished.append(row["success"])
        elif reason == "compiler-artifact" and row["package_id"] in selected:
            if "lib" in row["target"]["kind"] and row["fresh"] is False:
                seen.add(row["package_id"])
        elif reason == "compiler-message":
            msg = row["message"]
            code = (msg.get("code") or {}).get("code", "")
            if code in ("unknown_lints", "renamed_and_removed_lints"):
                raise ValueError("Compiler lint configuration not supported: " + msg["message"])
            if msg["level"] in ("error", "failure-note"):
                raise ValueError("Compiler reported an error")
            if row["package_id"] not in selected or code not in lint_codes:
                continue
            spans = [
                {
                    "path": span["file_name"],
                    "line": span["line_start"],
                    "column": span["column_start"],
                }
                for span in msg["spans"] if span["is_primary"]
            ]
            findings.append({
                "package": selected[row["package_id"]],
                "rule": code,
                "message": msg["message"],
                "locations": spans,
            })
    if finished != [True] or seen != set(selected):
        raise ValueError("Missing successful compilation or non-fresh library artifact")
    if control:
        hits = [hit for hit in findings if hit["rule"] == "clippy::format_push_string"]
        if len(hits) != 1 or len(hits[0]["locations"]) != 1:
            raise ValueError("Clippy positive/negative control failed")
        if hits[0]["locations"][0]["line"] != 3:
            raise ValueError("Clippy hit was not in the positive control")
    counts = Counter(hit["rule"] for hit in findings)
    return {
        "status": "MEASURED",
        "packages": sorted(packages),
        "scope": "non-fresh library targets",
        "findings": findings,
        "counts": {"clippy::" + lint: counts["clippy::" + lint] for lint in LINTS},
    }


def rapx_report(directory, log, control=False):
    # v0.10.0 writes one stats-PID.json after primary-crate analysis.
    # A successful cargo check alone does not demonstrate analyzer coverage.
    paths = sorted(directory.glob("stats-*.json"))
    if len(paths) != 1 or list(directory.glob("*.tmp")):
        raise ValueError("Expected one completed primary-library RAPx stats file")
    data = json.loads(paths[0].read_text())
    if set(data) != set(RAPX_KEYS) or any(
        type(data[key]) is not int or data[key] < 0 for key in RAPX_KEYS
    ):
        raise ValueError("Invalid RAPx statistics")
    if data["Functions checked"] <= 0 or data["Optimization findings"] != sum(
        data[key] for key in RAPX_KEYS[2:]
    ):
        raise ValueError("No RAPx analysis evidence or inconsistent findings")
    clean = re.sub(r"\x1b\[[0-?]*[ -/]*[@-~]", "", log)
    if "RAPx|ERROR|" in clean:
        raise ValueError("RAPx reported an analyzer error")
    if control:
        proved = [
            line for line in clean.splitlines()
            if "Proved redundant bounds check:" in line
        ]
        if (len(proved) != 1
                or not proved[0].endswith("Proved redundant bounds check: proved_loop_exit")
                or data["Bounds checking"] != 1):
            raise ValueError("RAPx positive/negative control failed")
    return {"status": "MEASURED", "scope": "one primary library", "counts": data}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="tool", required=True)
    sub.add_parser("lints")
    clippy = sub.add_parser("clippy")
    clippy.add_argument("messages", type=Path)
    clippy.add_argument("metadata", type=Path)
    clippy.add_argument("output", type=Path)
    clippy.add_argument("packages", nargs="+")
    clippy.add_argument("--control", action="store_true")
    rapx = sub.add_parser("rapx")
    rapx.add_argument("stats", type=Path)
    rapx.add_argument("log", type=Path)
    rapx.add_argument("output", type=Path)
    rapx.add_argument("--control", action="store_true")
    args = parser.parse_args()
    if args.tool == "lints":
        print("\n".join(LINTS))
        return
    if args.tool == "clippy":
        with args.messages.open() as stream:
            report = clippy_report(
                stream, json.loads(args.metadata.read_text()), args.packages, args.control
            )
    else:
        report = rapx_report(args.stats, args.log.read_text(), args.control)
    args.output.write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps({key: value for key, value in report.items() if key != "findings"}))


if __name__ == "__main__":
    main()
