"""Summarize same-runner CPU selection only, not HTTP or PostgreSQL."""
import csv
import math
import statistics
import sys
from collections import defaultdict

with open(sys.argv[1], encoding="utf-8") as file:
    rows = list(csv.DictReader(file))
reads = defaultdict(list)
active = defaultdict(list)
profiles = defaultdict(list)
builds = {}
snapshots = {}
for row in rows:
    key = (int(row["n"]), row["density"], row["variant"])
    if row["kind"] == "read":
        ns = int(row["ns"])
        reads[key].append(ns)
        profiles[key + (row["viewer"],)].append(ns)
        if row["viewer"] not in {"all-hidden", "invalid-session"}:
            active[key].append(ns)
    elif row["kind"] == "build":
        builds[key] = (int(row["ns"]), int(row["heap_bytes"]))
    elif row["kind"] == "snapshot":
        snapshots[key[:2]] = int(row["heap_bytes"])

assert len(reads) == 24 and len(builds) == 20 and len(snapshots) == 4
assert all(len(values) == 60 for values in reads.values())
assert len(profiles) == 240 and all(len(values) == 6 for values in profiles.values())
assert len(active) == 24 and all(len(values) == 48 for values in active.values())
assert all({r["round"] for r in rows if r["kind"] == "read" and
            (int(r["n"]), r["density"], r["variant"]) == key} == {"0", "1", "2", "3", "4", "5"}
           for key in reads)
print("## Candidate selection: CPU-only synthetic arena")
print("All 1440 exact ordered-pool comparisons passed.")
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

print("\n## Active profiles only (exclude intentionally empty/invalid requests)")
print("| Books | Density | Variant | Median (ms) | p95 (ms) |")
print("| ---: | --- | --- | ---: | ---: |")
for (n, density, variant), values in sorted(active.items()):
    p95 = sorted(values)[math.ceil(0.95 * len(values)) - 1] / 1e6
    print(f"| {n} | {density} | {variant} | {statistics.median(values)/1e6:.4f} | {p95:.4f} |")

print("\n## Small Hide profile latency (median milliseconds)")
print("| Books | Density | Variant | Guest | Two hides | 64 hides |")
print("| ---: | --- | --- | ---: | ---: | ---: |")
for n, density, variant in sorted(reads):
    medians = [statistics.median(profiles[n, density, variant, name])/1e6
               for name in ("guest", "two-hides", "64-hides")]
    print(f"| {n} | {density} | {variant} | " + " | ".join(f"{m:.4f}" for m in medians) + " |")
