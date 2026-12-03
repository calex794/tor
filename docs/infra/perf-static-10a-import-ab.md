# PERF-STATIC-10a — isolated import A/B

Compare the same baseline c3749cf5 with exactly two production file overlays
from accepted PRs #1443 (67e54aec) and #1445 (59964a87), not a newly invented
implementation. Identical release test source, Cargo.lock, PG18 service,
runner, connection limit 1, synthetic input and schema. Build both before
timing; separate executable hashes and exact commit IDs are retained.
The benchmark does not merge or deploy either branch.

1, 100 and 500 chapters; four fresh cloned databases per variant and
size, paired alternating execution order (24 measured samples).
Measure reservation, per-object checkpoint and finalization separately.
The original application methods execute actual PostgreSQL statements.
pg_stat_statements counts top-level application statements; the report
requires the ten affected operation categories to match expected counts
(10*N versus N+8 for a fresh import), and records all application SQL calls.
The full invariant join validates materialization in both variants.

Record phase wall times, PostgreSQL execution time and container CPU
delta, test-process CPU and peak RSS, PostgreSQL cgroup memory before and
after (not peak). Report medians and retain individual samples. CPU
measurements include fixture/validation and process overhead; PG container
CPU also includes background work. Four observations do not justify p95.
No timing-based hard threshold or claim of real S3 throughput, end-to-end
queued import, concurrent reader capacity, production performance or
Python/Rust speed ratio. Synthetic verification receipts only; existing
functional PG/MinIO checks remain mandatory.

Next: same-runner real mixed-reader/worker profile with PG pool contention,
then evaluate the separate mailbox/mentions/PACK optimizations. No
unapproved production access, no schema, flags or dependency changes.

## First measured evidence

Run [46452663762](https://github.com/calex794/tor/actions/runs/46452663762)
on harness commit 7a7a0cecee8809784e54e0e60d922e6909dce171: SUCCESS.
[Raw artifact](https://github.com/calex794/tor/actions/runs/46452663762/artifacts/15394208742),
24 complete samples, all exact metadata invariants and SQL counts passed.

| Chapters | Median baseline ms | Median optimized ms | Affected SQL calls |
|---:|---:|---:|---:|
| 1 | 19.719 | 19.270 | 10 -> 9 |
| 100 | 322.9445 | 123.5445 | 1000 -> 108 |
| 500 | 1512.346 | 527.508 | 5000 -> 508 |

500-item median reserve 156.6955 -> 49.1585 ms; checkpoint
480.6885 -> 305.5615 ms; finalize 871.2305 -> 170.2765 ms.
Total measured phase median is 2.87x faster (median of sums, not sum
of separate medians). App SQL total 5015 -> 523. Application process
CPU 0.26 -> 0.055 s (coarse time resolution), PG container CPU
0.985533 -> 0.4275575 s, app peak RSS 5838 -> 6972 KiB.
PG execution time 501.6442745 -> 260.38632 ms. PG memory before/after
179500/181484 -> 179742/181554 KiB; not peak memory or isolation of
one backend. No statistically supported p95 or production prediction.
The single-item sample shows no material demonstrated gain. Both
variants run the same synthetic metadata fixture; real S3, reader
contention and queued import are outside the evidence.

Architecture acceptance initially failed on the literal substring BASE_URL
inside TEST_DATABASE_URL; anchor the forbidden HTTP environment key rather
than matching a valid isolated PostgreSQL variable. This does not change
the benchmark, its runtime guards or the measured results.
