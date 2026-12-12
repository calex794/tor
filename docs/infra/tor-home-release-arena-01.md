# HOME-PERF-03 — release shelf algorithms

Evidence only; do not merge. Reuse existing isolated PG18 HTTP-load runner
and its 100k-book fixture, after existing catalogue tests. Exact baseline R0
extracted from main dcf57a4f source and checked at runtime.
R1 narrow GROUP BY and only hydrate the final 12 books. R2 transactionally
maintained ordered first-release fact projection and recursive keyset
top-K, live canonical book/chapter/current publication/version predicates
before selection, unique books and deterministic ties, no cached ACL.
R2 is not a cache of the final 12 results. It must walk past hidden,
future, revised or repeated releases, not drop cards after the cap.
No product schema, flags, pool, timeout, rights or serving code changes.
Diagnostic 50-minute workflow cap only; no live traffic.

100k catalogue; 30k, 300k and 303k synthetic first-release facts.
30k books, ten dense events per book and 3000 extra latest events from one
book in the skewed case. Exact R0 ordered oracle for every completed query,
caps 1/12/24, book hold/refill, chapter hold, future and version edit.
All three variants: 3 and 12 persistent psql clients, 32 requests each,
two opposite-order rounds on same runner, 36 stages, 8,640 logical
requests. Retain timeouts and all per-client outputs; 750/75ms query/lock
limits. QPS includes connection startup; client latency not pure PG CPU.
EXPLAIN ANALYZE BUFFERS for every shape/profile. Fixture seed times include
verification and do not isolate write overhead. Synthetic first-release
facts, not proof of actual author/outbox path. R2 projection trigger
and extra index are diagnostic; need independent production-grade
write/retention/truncate/race, permissions, actual author path, write
amplification, and HTTP end-to-end evidence before migration. No claim
that R2 beats R0 until measured.

A6 mass evidence #1802 run 49006530389: all 10368 logical reads correct,
3000 repaired in 1130ms, logical counts stable, no orphan. A4 throughput
120.83/124.67/124.93/124.98 vs A6 115.07/119.17/119.21/102.97
at 0/1/10/100% dirty. A6 not a universal win; retain A4 main.
Future benchmark for mixed HOME allocator must use its own exact
product policy (<=10 promoted out of 40), not the legacy 40-ad oracle.

## Round 2 — reject R2, constrain ordered authority lookup

First run 49007743620, exact head c9e03559, job 150739220555,
artifact 16631539179: sparse 30k R2 960/960 statement timeouts;
R0 and R1 all 960/960 successful, R1 not faster. At 12 clients
round 2, R0/R1 36.88/35.75 successful req/s, p95 354.516/370.260ms.
Dense control failed before measurements: Docker PostgreSQL could
not resize a shared memory segment to 16 MiB (ENOSPC). Preserve
original evidence. No inference about dense capacity from that run.

R3 retains R2's exact keyset and live predicates, but uses a correlated
LATERAL OFFSET 0 authority probe keyed to each fact (prevents flattening).
This is a planner hypothesis, not a measured improvement. Log the
actual EXPLAIN node evidence for every shape/profile and require both
R3 fact paths to use release_probe_order_idx. Compare R0/R1/R3 in
the same matrix. R2 stays in immutable prior commit/artifact, not
repeated. Diagnostic Docker --shm-size=512m, verify actual size,
record PG config; no change to statement timeout, ACL, runtime or
production PG. Rebenchmark all variants because environment changed.
