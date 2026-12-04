"""Validate all paired samples, then summarize per-case median trial metrics."""
import json
import statistics
import sys
from pathlib import Path


def main():
    lines = Path(sys.argv[1]).read_text(encoding="utf-8").splitlines()
    fixtures = [
        json.loads(line.removeprefix("PERF_PACK_FIXTURE "))
        for line in lines if line.startswith("PERF_PACK_FIXTURE ")
    ]
    assert len(fixtures) == 1, "missing or duplicated fixture"
    fixture = fixtures[0]
    assert fixture["chapters"] == 512
    assert 60_000_000 < fixture["decoded_bytes"] <= 128 * 1024 * 1024
    rows = [
        json.loads(line.removeprefix("PERF_PACK_CPU "))
        for line in lines if line.startswith("PERF_PACK_CPU ")
    ]
    expected = {
        (workers, repeat, mode)
        for workers in (1, 2)
        for repeat in range(4)
        for mode in ("Idle", "Inline", "Offload")
    }
    actual = {(row["workers"], row["repeat"], row["mode"]) for row in rows}
    assert len(rows) == len(expected) and actual == expected
    for row in rows:
        for name, count in (
            ("timer_lag", 400),
            ("reader_start_lag", 800),
            ("reader_completion_from_due", 800),
            ("reader_service", 800),
            ("proof_wall", 0 if row["mode"] == "Idle" else 16),
        ):
            metric = row["metrics"][name]
            assert metric["count"] == len(metric["samples_us"]) == count
            raw = sorted(metric["samples_us"])
            assert all(isinstance(value, int) and value >= 0 for value in raw)
            if raw:
                for percentile in (50, 95, 99):
                    rank = (len(raw) * percentile + 99) // 100
                    assert metric[f"p{percentile}_us"] == raw[rank - 1]
                assert metric["max_us"] == raw[-1]
    print("### PACK CPU experiment — median of four trial statistics (ms)")
    print()
    print(f"Fixture: {fixture['chapters']} chapters, {fixture['decoded_bytes']} decoded bytes.")
    print()
    print("| Tokio workers | Mode | Timer p99 | Reader p50 | Reader p95 | Reader p99 | Worst reader | Proof p50 |")
    print("| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |")
    for workers in (1, 2):
        for mode in ("Idle", "Inline", "Offload"):
            group = [row["metrics"] for row in rows if row["workers"] == workers and row["mode"] == mode]
            def median_ms(name, key):
                return statistics.median(row[name][key] for row in group) / 1000
            reader = "reader_completion_from_due"
            proof = "-" if mode == "Idle" else f"{median_ms('proof_wall', 'p50_us'):.3f}"
            worst = max(row[reader]["max_us"] for row in group) / 1000
            print(f"| {workers} | {mode} | {median_ms('timer_lag', 'p99_us'):.3f} | "
                  f"{median_ms(reader, 'p50_us'):.3f} | {median_ms(reader, 'p95_us'):.3f} | "
                  f"{median_ms(reader, 'p99_us'):.3f} | {worst:.3f} | {proof} |")
    print()
    print("Advisory only. In-memory CPU primitives, not production HTTP, S3, or PostgreSQL latency.")


if __name__ == "__main__":
    main()
