#!/usr/bin/env python3
"""Report actual shell measurements from logs of ONE Integration CI run."""
import argparse
import json
from pathlib import Path
from ui_viewport_coverage import manifest

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("logs", nargs="+", type=Path)
    args = parser.parse_args()
    expected = {(row["screen_id"], width) for row in manifest() for width in (1440, 390)}
    observed = {}
    for logfile in args.logs:
        for line in logfile.read_text(encoding="utf-8", errors="replace").splitlines():
            if "TOR_SHELL_AUDIT " not in line:
                continue
            row = json.loads(line.split("TOR_SHELL_AUDIT ", 1)[1])
            key = row["screen"], row["width"]
            if key not in expected:
                raise ValueError(f"Unknown audit pair {key}")
            if row["result"] not in ("pass", "fail"):
                raise ValueError(f"Invalid audit result {key}")
            observed.setdefault(key, set()).add(row["result"])
    missing = expected - observed.keys()
    failed = {key for key, results in observed.items() if "fail" in results}
    passed = expected - missing - failed
    complete = sum(all((row["screen_id"], width) in passed for width in (1440, 390))
                   for row in manifest())
    print(f"TOR_SHELL_COVERAGE screens_passed={complete}/{len(expected)//2} "
          f"pairs_passed={len(passed)}/{len(expected)} failed={len(failed)} missing={len(missing)}")
    for label, keys in (("failed", failed), ("missing", missing)):
        for screen, width in sorted(keys):
            print(label, width, screen)
    return int(bool(missing or failed))

if __name__ == "__main__":
    raise SystemExit(main())
