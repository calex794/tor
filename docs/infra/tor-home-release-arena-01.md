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
