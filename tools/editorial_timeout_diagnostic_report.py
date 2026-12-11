"""Extract only the relevant synthetic editorial SQL evidence; never upload raw logs."""
import json
import re
import sys
from pathlib import Path

PREFIX = re.compile(r"(?m)^\d{4}-\d\d-\d\d \d\d:\d\d:\d\d(?:\.\d+)? UTC \[(\d+)\] ")
QUERY = "WITH visible AS NOT MATERIALIZED"
DURATION = re.compile(r"duration: ([\d.]+) ms\s+execute\b")
PLAN = re.compile(r"duration: ([\d.]+) ms\s+plan:")


def extract(raw):
    matches = list(PREFIX.finditer(raw))
    timings, plans, failures = [], [], []
    pending = {}
    for i, match in enumerate(matches):
        end = matches[i + 1].start() if i + 1 < len(matches) else len(raw)
        record = raw[match.start():end].rstrip()
        pid = match.group(1)
        if "ERROR:" in record and (
            "statement timeout" in record
            or "lock timeout" in record
            or "could not map dynamic shared memory segment" in record
        ):
            pending[pid] = record.splitlines()[0]
            if "could not map dynamic shared memory segment" in record:
                failures.append({"kind": "parallel-worker", "record": pending[pid]})
        if QUERY not in record or "duplicate_rank" not in record:
            continue
        duration = DURATION.search(record)
        plan = PLAN.search(record)
        if duration:
            timings.append(float(duration.group(1)))
        elif plan:
            plans.append({"duration_ms": float(plan.group(1)), "plan": record})
        elif "STATEMENT:" in record or "ERROR:" in record:
            failures.append({
                "kind": "editorial-query-error",
                "record": pending.pop(pid, record.splitlines()[0]),
            })
    return {"execute_ms": timings, "plans": plans, "failures": failures}


def main():
    raw, output, phase, result = sys.argv[1:]
    evidence = extract(Path(raw).read_text(errors="replace"))
    evidence["test_exit"] = int(result)
    evidence["phase"] = phase
    Path(output + ".json").write_text(json.dumps(evidence, indent=2) + "\n")
    # Successful original test must have exactly two executed editorial reads.
    # A missing log or plan is an evidence failure, not a passing reproduction.
    if not int(result):
        if len(evidence["execute_ms"]) != 2:
            raise SystemExit("Missing or unexpected editorial execute durations")
        if phase == "plan" and len(evidence["plans"]) != 2:
            raise SystemExit("Missing or unexpected auto_explain plans")


if __name__ == "__main__":
    main()
