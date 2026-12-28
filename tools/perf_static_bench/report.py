"""Fail closed on incomplete isolated PG A/B evidence; report medians, not p95."""
import csv
import json
import math
from pathlib import Path
import re
import statistics
import sys

SIZES = (1, 100, 500)
TRIALS = 4
PHASES = ("reserve", "checkpoint", "finalize")


def require(ok, message):
    if not ok:
        raise ValueError(message)


def parse_run(root, variant, n, trial):
    folder = root / f"{n}-{trial}-{variant}"
    output = (folder / "test.log").read_text()
    matches = re.findall(
        r"PERF_AB n=(\d+) bytes=(\d+) reserve_us=(\d+) checkpoint_us=(\d+) "
        r"finalize_us=(\d+) exact=(\d+)", output
    )
    require(len(matches) == 1, f"{folder}: missing unique result")
    got_n, size, reserve, checkpoint, finalize, exact = map(int, matches[0])
    require(got_n == exact == n and 0 < size < 700_000, "incorrect fixture")
    require(min(reserve, checkpoint, finalize) > 0, "missing elapsed time")
    rows = json.loads((folder / "pg.json").read_text())
    require(isinstance(rows, list) and rows, "empty PG evidence")
    counts = dict.fromkeys(("reserve", "receipt_insert", "receipt_read", "proof",
                           "chapter", "version", "shape", "object", "publication",
                           "visibility"), 0)
    for row in rows:
        q = " ".join(row["query"].lower().split())
        calls = row["calls"]
        require(type(calls) is int and calls > 0, "invalid calls")
        # Do not count setup, terminal invariant checks or transaction control.
        if "insert into free_chapter_import_reservations" in q:
            counts["reserve"] += calls
        elif q.startswith("insert into free_chapter_import_uploads"):
            counts["receipt_insert"] += calls
        elif q.startswith("select exists") and "from free_chapter_import_uploads" in q:
            counts["receipt_read"] += calls
        elif ("from free_chapter_import_reservations r" in q
              and "join free_chapter_import_uploads u" in q
              and (q.startswith("select exists") or q.startswith("select r.chapter_id"))):
            counts["proof"] += calls
        else:
            for name, prefix in (
                ("chapter", "insert into chapters"),
                ("version", "insert into chapter_versions"),
                ("shape", "insert into chapter_version_content_shapes"),
                ("object", "insert into free_chapter_storage_objects"),
                ("publication", "insert into chapter_publications"),
                ("visibility", "update chapters"),
            ):
                if re.match(re.escape(prefix) + r"(?:\s|\()", q):
                    counts[name] += calls
                    break
    expected = {name: n for name in counts}
    if variant == "optimized":
        expected = {name: 1 for name in counts}
        expected["receipt_insert"] = n
        expected["receipt_read"] = 0
    require(counts == expected, f"{folder}: SQL calls {counts}, expected {expected}")
    fields = dict(line.split("=", 1) for line in (folder / "process.txt").read_text().splitlines())
    user, system, rss = float(fields["user_s"]), float(fields["system_s"]), int(fields["rss_kib"])
    require(all(math.isfinite(x) and x >= 0 for x in (user, system)) and rss > 0,
            "invalid process metrics")
    pg_metrics = [float(row["total_exec_time"]) for row in rows]
    require(all(math.isfinite(x) and x >= 0 for x in pg_metrics), "invalid PG time")
    db = (folder / "pg-resource.txt").read_text().strip().split()
    require(len(db) == 3, "missing DB resource samples")
    cpu, mem_before, mem_after = map(int, db)
    require(cpu >= 0 and min(mem_before, mem_after) > 0, "invalid cgroup measurements")
    return {
        "variant": variant, "chapters": n, "trial": trial, "bytes": size,
        "reserve_ms": reserve / 1000, "checkpoint_ms": checkpoint / 1000,
        "finalize_ms": finalize / 1000,
        "measured_ms": (reserve + checkpoint + finalize) / 1000,
        "changed_sql_calls": sum(counts.values()),
        "app_sql_calls": sum(row["calls"] for row in rows),
        "pg_exec_ms": sum(pg_metrics),
        "app_cpu_s": user + system, "app_peak_rss_kib": rss,
        "pg_container_cpu_s": cpu / 1_000_000,
        "pg_memory_before_kib": mem_before // 1024,
        "pg_memory_after_kib": mem_after // 1024,
    }


def main():
    root = Path(sys.argv[1])
    runs = [parse_run(root, variant, n, trial)
            for n in SIZES for trial in range(1, TRIALS + 1)
            for variant in ("baseline", "optimized")]
    for n in SIZES:
        require(len({row["bytes"] for row in runs if row["chapters"] == n}) == 1,
                "different payload sizes between variants")
    with (root / "samples.csv").open("w") as out:
        writer = csv.DictWriter(out, fieldnames=list(runs[0]))
        writer.writeheader()
        writer.writerows(runs)
    metrics = [k for k in runs[0] if k not in ("variant", "chapters", "trial", "bytes")]
    results = []
    for n in SIZES:
        medians = {}
        for variant in ("baseline", "optimized"):
            selected = [r for r in runs if r["chapters"] == n and r["variant"] == variant]
            medians[variant] = {k: statistics.median(r[k] for r in selected) for k in metrics}
        results.append({"chapters": n, **medians})
    summary = {"trials_per_variant_size": TRIALS, "samples": len(runs),
               "status": "ISOLATED_PG_METADATA_AB", "medians": results}
    rendered = json.dumps(summary, indent=2)
    (root / "summary.json").write_text(rendered + "\n")
    print(rendered)


if __name__ == "__main__":
    main()
