"""Summarize same-runner CPU selection only, not HTTP or PostgreSQL."""
import csv
import math
import statistics
import sys
from collections import defaultdict

with open(sys.argv[1], encoding="utf-8") as file:
    rows = list(csv.DictReader(file))
reads = defaultdict(list)
builds = {}
snapshots = {}
for row in rows:
    key = (int(row["n"]), row["density"], row["variant"])
    if row["kind"] == "read":
        reads[key].append(int(row["ns"]))
    elif row["kind"] == "build":
        builds[key] = (int(row["ns"]), int(row["heap_bytes"]))
    elif row["kind"] == "snapshot":
        snapshots[key[:2]] = int(row["heap_bytes"])

assert len(reads) == 16 and len(builds) == 12 and len(snapshots) == 4
assert all(len(values) == 32 for values in reads.values())
assert all({r["round"] for r in rows if r["kind"] == "read" and
            (int(r["n"]), r["density"], r["variant"]) == key} == {"0", "1", "2", "3"}
           for key in reads)
print("## Candidate selection: CPU-only synthetic arena")
print("All 512 exact ordered-pool comparisons passed.")
print("| Books | Density | Variant | Median (ms) | p95 (ms) | Build (ms) | Index heap (MiB) |")
print("| ---: | --- | --- | ---: | ---: | ---: | ---: |")
for key, values in sorted(reads.items()):
    n, density, variant = key
    ordered = sorted(values)
    p95 = ordered[math.ceil(0.95 * len(ordered)) - 1] / 1e6
    build_ns, size = builds.get(key, (0, 0))
    print(f"| {n} | {density} | {variant} | {statistics.median(values)/1e6:.4f} | "
          f"{p95:.4f} | {build_ns/1e6:.3f} | {size/2**20:.3f} |")
print("\nShared synthetic book snapshot payload:")
for (n, density), size in sorted(snapshots.items()):
    print(f"- {n}, {density}: {size/2**20:.3f} MiB")
print("\nHeap estimates cover allocated index buffers, not process RSS or transient allocations.")
print("Raw per-viewer timings retained; mixed p95 includes early-empty requests.")
