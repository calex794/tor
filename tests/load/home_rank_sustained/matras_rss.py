#!/usr/bin/env python3
"""Run the compiled lib test in isolated processes; never profile cargo/rustc."""
import csv
import json
import os
from pathlib import Path
import statistics
import subprocess
import sys

compile_log, output_dir = map(Path, sys.argv[1:])
output_dir.mkdir(parents=True, exist_ok=True)
executables = set()
for line in compile_log.read_text().splitlines():
    try:
        event = json.loads(line)
    except json.JSONDecodeError:
        continue
    if (event.get("reason") == "compiler-artifact"
        and event.get("target", {}).get("name") == "tor_ads"
        and event.get("profile", {}).get("test")
        and event.get("executable")):
        executables.add(event["executable"])
assert len(executables) == 1, executables
binary = Path(executables.pop()).resolve()
assert binary.is_file()
test = ("repositories::editorial::home_rank::ci_blocks::matras_directory::"
        "batch::whole::rss::isolated_generation_rss")
n = int(os.environ["HOME_INDEX_BOOKS"])
assert n in (100_000, 1_000_000)
arms = ["dense", "flat", "normal", "packed", "fused"]
records = []
digests = {}
expected_phases = {(0, stage) for stage in ("baseline", "input", "built", "warm")}
expected_phases |= {(step, stage) for step in range(1, 13)
                    for stage in ("before", "held", "verified", "released")}
expected_phases.add((13, "dropped"))

def parse(line, marker):
    return dict(word.split("=", 1) for word in line.split(marker, 1)[1].split())

for fixture in ("balanced", "all_basic_organic"):
    for repeat in range(3):
        for arm in arms[repeat:] + arms[:repeat]:
            env = dict(os.environ, HOME_INDEX_ARM=arm, HOME_INDEX_FIXTURE=fixture,
                       HOME_INDEX_REPEAT=str(repeat))
            name = f"{fixture}-{repeat}-{arm}"
            log = output_dir / f"{name}.log"
            with log.open("w") as stream:
                result = subprocess.run(
                    [str(binary), "--exact", test, "--ignored", "--nocapture",
                     "--test-threads=1"],
                    env=env, stdout=stream, stderr=subprocess.STDOUT, timeout=180,
                    check=False,
                )
            raw = log.read_text()
            print(raw, flush=True)
            assert result.returncode == 0, name
            assert "HOME_MATRAS_RSS_OK " in raw and "1 passed; 0 failed" in raw, name
            phases = {}
            hashes = {}
            for line in raw.splitlines():
                if "HOME_MATRAS_RSS " in line:
                    row = parse(line, "HOME_MATRAS_RSS ")
                    key = (int(row["step"]), row["stage"])
                    assert key not in phases, (name, key)
                    phases[key] = row
                elif "HOME_MATRAS_RSS_DIGEST " in line:
                    row = parse(line, "HOME_MATRAS_RSS_DIGEST ")
                    step = int(row["step"])
                    assert step not in hashes
                    hashes[step] = row["value"]
            assert set(phases) == expected_phases, name
            assert set(hashes) == set(range(13)), name
            if fixture in digests:
                assert hashes == digests[fixture], ("selection mismatch", name)
            else:
                digests[fixture] = hashes
            for row in phases.values():
                records.append(dict(books=n, fixture=fixture, arm=arm,
                                    repeat=repeat, **row))

with (output_dir / "phases.csv").open("w", newline="") as stream:
    writer = csv.DictWriter(stream, fieldnames=list(records[0]))
    writer.writeheader()
    writer.writerows(records)

# Preserve each phase row; summary uses within-process peaks/deltas then
# medians and ranges across three fresh processes. No cross-arm subtraction
# of two unrelated process high-water marks.
summaries = []
for fixture in ("balanced", "all_basic_organic"):
    for arm in arms:
        runs = []
        for repeat in range(3):
            rows = {(int(r["step"]), r["stage"]): r for r in records
                    if r["fixture"] == fixture and r["arm"] == arm and r["repeat"] == repeat}
            def metric(step, stage, field):
                return int(rows[(step, stage)][field])
            reset_ok = all(metric(step, "held", "reset") == 1 for step in range(1, 13))
            runs.append({
                "baseline_kib": metric(0, "baseline", "rss_kib"),
                "built_kib": metric(0, "built", "rss_kib"),
                "warm_kib": metric(0, "warm", "rss_kib"),
                "max_held_kib": max(metric(i, "held", "rss_kib") for i in range(1, 13)),
                "max_released_kib": max(metric(i, "released", "rss_kib") for i in range(1, 13)),
                "final_released_kib": metric(12, "released", "rss_kib"),
                "dropped_kib": metric(13, "dropped", "rss_kib"),
                "max_sampled_hwm_kib": max(int(r["hwm_kib"]) for r in rows.values()),
                "max_update_phase_hwm_kib": (
                    max(metric(i, "held", "hwm_kib") for i in range(1, 13))
                    if reset_ok else None
                ),
                "max_update_ns": max(metric(i, "held", "elapsed_ns") for i in range(1, 13)),
            })
        summary = dict(books=n, fixture=fixture, arm=arm)
        for key in runs[0]:
            values = [r[key] for r in runs]
            summary[key] = (
                dict(median=statistics.median(values), minimum=min(values), maximum=max(values))
                if all(v is not None for v in values) else None
            )
        summaries.append(summary)
        print("HOME_MATRAS_RSS_SUMMARY " + json.dumps(summary, sort_keys=True), flush=True)
(output_dir / "summary.json").write_text(json.dumps(summaries, indent=2))
assert len(records) == 30 * len(expected_phases)
print(f"HOME_MATRAS_RSS_ALL_OK books={n} processes=30 phase_rows={len(records)} digests_per_process=13")
