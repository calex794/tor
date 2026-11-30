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
