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

## HOME-PERF-13 — R4/R5 concurrent large catalogue screen

Independent installed cost clone #1810, commit 1413bd05, job
151142906412: all 120 small-catalogue comparisons passed. Median
all-visible / hidden-prefix / one-hot-book / all-hidden ms:
R0 40.601 / 17.3245 / 18.1825 / 4.482;
R3 0.8265 / 60.35 / 60.7505 / 59.783;
R4-128 1.743 / 18.1755 / 18.3 / 5.0235;
R5 0.828 / 12.4645 / 14.354 / 11.9325.
R4-512 rejected for this round (worse than R4-128 in all medians).
R5 provisional leader, R4-128 competitive for empty catalogue.
R3 release write WAL insert-LSN delta 351664 -> 717384 bytes
for 1000 events including commit (approximate cluster measurement).

Port the two exact tested SQL alternatives, changing only the
projection relation name, into this separate evidence-only arena.
Retain R0 and R3 controls, exact R0 ordered rows for every completed
read, live mutation parity, caps 1/12/24, and plan evidence. Five
profiles: sparse30k, dense300k, hot303k, hot303k with 95% fixture
books (including hot book) held, and all books held. No final
result truncation; all-hidden oracle must be empty. Use existing
tor_app connection, unchanged 750/75ms budgets, same service
configuration, two reversed arm orders, 3/12 clients, 16 requests
per client per stage; 80 stages, 9600 logical requests. Reduce
per-client sample count from 32 to 16 to contain CI cost; do not
interpret the shorter run as long-term production throughput.
Record candidate errors/timeouts/mismatches separately; do not
turn errors into empty success. R0 historical shared-memory
failures remain possible. No production migration, runtime change,
merging or deployment. Test the actual selected algorithm again
on the production-grade projection and whole homepage.

## HOME-PERF-19 — generation invalidation cost

Previous R5 comparison retained in run 49134209625 at 956db270;
2400/2400 exact R5 reads. This next diagnostic revision replaces
only the branch-specific arena step, after the same 100k setup;
the R0/R3/R4/R5 query manifest and prior harness remain available.

E0 is the exact broad #1813 epoch trigger DDL. E1 keeps INSERT,
DELETE and TRUNCATE invalidation and compares old/new transition
tables for UPDATE using only the numeric snapshot's dependencies:
book identity, creation order, public bounds, visibility/tier,
deletion/hold and audience; campaign identity, book/slot, status,
priority and start/end. Revision, title and daily target remain
live hydration fields and never authorize via the generation.
Campaign time edges are still fenced by the existing token clock;
changing even a future edge must invalidate. This is diagnostic
DDL, not a migration or a completed production solution.

Reuse original 100k catalogue and 10k campaigns, exact numeric
snapshot query copied from #1813. Compare 13 rollback cases per
arm, checking revision delta and full numeric snapshot fingerprints
within one RR transaction; confirm no committed change after rollback.
Four controlled distinct-row lock probes: E0 title-title must
hit the epoch lock budget; E1 title-title and relevant-title must
not; E1 relevant-relevant still serializes and is expected to time
out. Require error context to identify our epoch function, not an
unrelated production constraint. No lock budget change.

Two reversed rounds, 3/12 concurrent disjoint writers, 20 updates
per writer (90% title, 10% created_at): 1200 attempted committed
writes, measure p95/median, successful throughput, timeouts, and
exact committed epoch increments. Reuse 750ms statement and 75ms
lock screens. This does not measure continuous HTTP, actual owner
Save throughput, physical rebuild frequency or all concurrent
mutation paths. A single global counter still serializes relevant
writes; further sharding or projection alternatives may be needed.
No production changes and do not merge this diagnostic branch.

Historical #1808 predates the daily-view-target migration. If the
tested merge snapshot does not already contain it, install the exact
additive DDL from main 28ae488d in the isolated test database only;
require the named valid constraint before measuring. Repeat E1
installation safely for reversed rounds. Run ANALYZE as the fixture
owner, not as the restricted application role.
