"""Require complete immutable-generation trials; report CPU-only timing."""
import csv
import math
import statistics
import sys
from collections import defaultdict

with open(sys.argv[1], encoding="utf-8") as file:
    rows = list(csv.DictReader(file))

reads = defaultdict(list)
refresh = {}
publish = {}
counts = defaultdict(int)
for row in rows:
    key = (int(row["n"]), row["variant"], int(row["clients"]), int(row["round"]))
    kind = row["kind"]
    if kind == "read":
        assert row["generation"] in {"0", "1"}
        assert row["phase"] in {"refresh", "after"}
        if row["phase"] == "after":
            assert row["generation"] == "1"
        counts[key + (row["worker"], row["phase"], row["profile"])] += 1
        # Invalid/empty requests must pass parity but must not improve the
        # percentile of requests performing actual candidate work.
        if row["profile"] not in {"all-hidden", "invalid-session"}:
            reads[key[:3] + (row["phase"],)].append(int(row["ns"]))
    elif kind == "refresh":
        assert key not in refresh and row["reclaimed"] == "true"
        refresh[key] = (int(row["ns"]), int(row["bytes"]))
    elif kind == "publish":
        assert key not in publish and row["reclaimed"] == "true"
        publish[key] = int(row["ns"])
    else:
        raise AssertionError(kind)

assert len(refresh) == len(publish) == 48 and set(refresh) == set(publish)
assert sum(counts.values()) == 43520
assert len(reads) == 48
for key in refresh:
    workers = {str(worker) for worker in range(key[2])}
    observed = {k[4] for k in counts if k[:4] == key}
    assert observed == workers
    for worker in workers:
        for phase in ("refresh", "after"):
            profiles = [v for k, v in counts.items() if k[:6] == key + (worker, phase)]
            assert len(profiles) == 10 and profiles == [8] * 10

def p95_ms(values):
    return sorted(values)[math.ceil(len(values) * 0.95) - 1] / 1e6

print("## Concurrent immutable-generation arena")
print("43520 exact selections, 48 rebuilds, all old generations reclaimed.")
print("| Books | Arm | Clients | Refresh-phase p95 ms | Post-publish p95 ms | Rebuild median ms | Publish max us | Two generations MiB |")
print("| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |")
for key in sorted({k[:3] for k in refresh}):
    rebuilds = [v for k, v in refresh.items() if k[:3] == key]
    swaps = [v for k, v in publish.items() if k[:3] == key]
    n, arm, clients = key
    print(f"| {n} | {arm} | {clients} | {p95_ms(reads[key + ('refresh',)]):.4f} | "
          f"{p95_ms(reads[key + ('after',)]):.4f} | "
          f"{statistics.median(v[0] for v in rebuilds)/1e6:.3f} | "
          f"{max(swaps)/1e3:.3f} | {max(v[1] for v in rebuilds)/2**20:.3f} |")
print("\nRefresh phase may include selections from either complete generation.")
print("The reported two-generation payload excludes source fixtures, viewer preferences, transient allocations and process overhead.")
print("Not a rate-limited HTTP load, continuous update stream or live ACL/freshness test.")
