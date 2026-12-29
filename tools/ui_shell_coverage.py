#!/usr/bin/env python3
"""Verify registered HTML shell receipts from ONE Integration CI run."""
import argparse
import json
from pathlib import Path
from ui_viewport_coverage import manifest, read_rows


def shell_coverage(logs, sha=None, run=None):
    families = {row["screen_id"]: row["family"] for row in read_rows("shell-contract.tsv")}
    expected = {(row["screen_id"], width) for row in manifest() for width in (1440, 390)}
    if set(families) != {key[0] for key in expected}:
        raise ValueError("shell contract differs from viewport registry")
    observed = {}
    findings = {}
    for logfile in logs:
        for line in logfile.read_text(encoding="utf-8", errors="replace").splitlines():
            if "TOR_SHELL_AUDIT " not in line:
                continue
            row = json.loads(line.split("TOR_SHELL_AUDIT ", 1)[1])
            key = row["screen"], row["width"]
            if key not in expected:
                raise ValueError(f"Unknown audit pair {key}")
            if row["result"] not in ("pass", "fail"):
                raise ValueError(f"Invalid audit result {key}")
            if sha is not None:
                if row.get("sha") != sha or row.get("run") != run:
                    raise ValueError(f"stale or foreign checkout receipt {key}")
                if row.get("family") != families[key[0]]:
                    raise ValueError(f"wrong shell contract family {key}")
                issues = row.get("issues")
                if (not isinstance(issues, list) or not all(isinstance(s, str) for s in issues)
                        or bool(issues) != (row["result"] == "fail")
                        or not isinstance(row.get("geometry", {}).get("shape"), dict)):
                    raise ValueError(f"malformed structural receipt {key}")
            observed.setdefault(key, set()).add(row["result"])
            findings.setdefault(key, set()).update(row.get("issues", []))
    missing = expected - observed.keys()
    failed = {key for key, results in observed.items() if "fail" in results}
    passed = expected - missing - failed
    complete = sum(all((row["screen_id"], width) in passed for width in (1440, 390))
                   for row in manifest())
    return expected, passed, failed, missing, findings, complete


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("logs", nargs="*", type=Path)
    parser.add_argument("--receipt-dir", type=Path)
    parser.add_argument("--sha")
    parser.add_argument("--run")
    parser.add_argument("--allow-missing", action="store_true",
                        help="selected subset only; observed violations still fail")
    args = parser.parse_args()
    if bool(args.sha) != bool(args.run):
        parser.error("--sha and --run must be supplied together")
    if args.receipt_dir is not None and not args.sha:
        parser.error("current-run receipt directory requires SHA and run binding")
    logs = args.logs
    if args.receipt_dir is not None:
        logs += sorted(args.receipt_dir.rglob("tor-shell-audit.log"))
    if not logs:
        parser.error("no shell audit receipts")
    expected, passed, failed, missing, findings, complete = shell_coverage(logs, args.sha, args.run)
    print(f"TOR_SHELL_COVERAGE screens_passed={complete}/{len(expected)//2} "
          f"pairs_passed={len(passed)}/{len(expected)} failed={len(failed)} missing={len(missing)}")
    for screen, width in sorted(failed):
        print("failed", width, screen, "|", ", ".join(sorted(findings[(screen, width)])))
    for screen, width in sorted(missing):
        print("missing", width, screen)
    return int(bool(failed or (missing and not args.allow_missing)))


if __name__ == "__main__":
    raise SystemExit(main())
