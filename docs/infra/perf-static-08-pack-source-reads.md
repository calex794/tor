# PERF-STATIC-08 / DROP-R4b3/R4c — bounded PACK source reads

The planner constructs and verifies the exact immutable PACK descriptor;
the fenced worker must independently verify its current approved SINGLE
sources before building the same candidate. Do not treat a planner proof
as a later S3 availability check. Independent post-PUT PACK and sidecar
readback, activation reproof and rollback reproof remain unchanged.

Reduce the worker's PostgreSQL source inventory from one lease/owner check
plus N exact source SELECTs to one lease/owner check plus one ordered
inventory SELECT. Match every frame's chapter/version identity, hash,
size, bucket and object key; fail closed on missing or held editions.
Use input ordinality rather than unspecified database row order.
The final locked B authority check is unchanged.

Share a bounded pairwise source GET helper between the planner and worker.
Each invocation has at most two in-flight GETs, no spawned/detached tasks,
and preserves original order. Prevalidate every locator and total decoded
budget before I/O. Failed pairs stop later reads and drop the sibling
future. No cross-stage proof cache, new runtime flags, PUT change,
publication, schema or dependency changes.

For a 64-edition automatic PACK, worker inventory SQL count is 65 -> 2.
S3 GET count is unchanged; ideal latency-limited read rounds 64 -> 32
per stage. This is a structural bound, not a measured latency speedup or
a reduction of storage traffic. Both background services together may
issue four concurrent reads rather than two; reader/activation paths are
unchanged. Benchmark on representative S3 latency before increasing limits.

Tests: mock source barrier proves two concurrent reads, ordered results,
cancellation on error and no I/O on invalid final member. Existing
DROP-R4b1/R4c PG/MinIO integration tests cover the actual worker and
planner, with explicit approved-source order and moderation denial added.
