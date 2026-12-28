# PERF-STATIC-10b-1 — SINGLE metadata + reader contention

The existing S023 mixed acceptance exercises the historical PG-body worker,
not the new SINGLE metadata path. Keep it unchanged and extend its existing
required target with one independent real PostgreSQL scenario.

On the ordinary PgCatalog three-connection pool, use actual Axum catalog,
book, reader-shell and authenticated 100-peer mailbox routes (40 requests
each, four concurrent tasks, 5 ms delay after each response); also sample
actual pool acquisition wait 40 times. Warm up each route and assert every
response contains the expected fixture. Run reader/mail traffic alone, then
a 500-chapter import metadata transaction sequence alone, then both together
on another private draft. Record numeric nearest-rank p50/p95/max, number
of requests started while import was active, and import elapsed time.
All 500 exact metadata links and draft visibility must survive each import.
No production access or HTTP network load. The public reader is a legacy
PG-backed fixture, not a test of S3 Range or its bandwidth.

Use the actual optimized PgFreeS3Publication reservation, per-object
checkpoint and finalization methods. The receipts are synthetic; no S3
traffic, job lease or queue parsing in this test. No production code,
schema, dependency or runtime setting changes. No added test target or
workflow: the existing required foundation command runs this module.

This is an isolated idle/contended comparison on the current code, not yet
a release-mode before/after benchmark. Single 40-observation route samples
and sequential order are not production p95 or statistical proof. Keep only
a loose liveness budget; investigate unexpected failures rather than hiding
them. Next: reuse the accepted #1448 same-runner framework to compare the
identical scenario against the pre-optimization files, with fresh cloned
databases, repeated paired order and Release binaries.
