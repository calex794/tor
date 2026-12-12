# TOR-ALGO-04 — shared candidate cache A5 (evidence only; never merge)

A5 reuses the A4 winner assignments across all viewers, storing only slot,
book ID, campaign ID, revision and priority. It does NOT cache titles,
session state, visibility, grants, hidden preferences, current host, final
rotation, or final cards. Preserve A4 predicates and limits byte-for-byte
after candidate selection. No production migrations or application changes.

The diagnostic cache lives in an isolated PG18 schema. Every campaign
INSERT/UPDATE/DELETE (including row-level cascades) or TRUNCATE invalidates
the generation in the same transaction. Refresh builds all four slots in
one repeatable-read transaction. Every read checks generation and the exact
time window [built_at, next active start/end) in its own snapshot. A miss,
unbuilt cache or scheduled boundary uses the exact A4 live winner selection.
An old refresh may be stale, but its generation cannot authorize stale rows.
Only one refresh writer is used; its cost is recorded. Runtime scheduler,
multi-writer refresh coordination, permissions migration, write contention,
concurrent refresh/mutation and production fallback on cache infrastructure
failure must be validated separately before any production integration.

Contract checks: unbuilt fallback, same warm output, no executed campaign
scan in a warm EXPLAIN, hidden book, revoked session, rollback, committed
pause, refresh, real scheduled start/end without writes. Stable synthetic
load uses the existing independent ordered fixture oracle, three profiles
through 1M books, 1/8/24 persistent clients, 48 requests/client, mixed roles.
9,504 auto-plan and 768 generic-plan executions planned. 24 x 48 = 1,152
closed-loop logical requests per variant/profile; not 1,000 simultaneous
HTTP clients. No claims about whole-site capacity. Keep 750/75ms limits,
count every error/mismatch, record p95/p99 only with enough samples.
Measure cache rebuild time and plan loops. A5 must match A4/oracle and
improve meaningful throughput/tail latency to justify its added complexity.
Never merge this diagnostic branch; keep #1799 and #1800 independent.

## Round two: split warm/cold execution (A5B)

First run #1802 / 48983759435, job 150662394866: all mutation assertions
completed; zero incorrect results. A5 rejected: 1M / 24 clients, A4 vs A5
132.34 vs 120.17 successful SQL requests/s, p95 239.834 vs 540.990 ms,
p99 305.939 vs 663.831 ms, A5 one timeout. At 1M / 8 forced generic
141.21 vs 52.81 req/s. Do not deploy A5. The no-scan assertion alone
does not establish performance; combined fallback branches may alter the
planner estimates, a hypothesis requiring further evidence.

A5B removes the fallback branch entirely from the prepared warm query.
The epoch/time gate is read in the same REPEATABLE READ transaction as
the selected prepared statement. On miss use unchanged A4; gate failure
is a recorded failure, not an authorized hit. Sum gate and card SQL
client times, include all transaction/branch overhead in wall throughput.
Compare three variants across the existing matrix (14,256 auto-plan +
1,152 forced generic executions). Record exact cache hits/misses and
generic/custom EXPLAIN plans. Reject A5B timeouts, errors, mismatches or
unexpected misses in stable warm workload. Retain A5 timeouts as evidence,
not as an A5B failure. Mutation checks now compare all three in one snapshot.
No change to the original runtime or CI gates. No concurrent refresh
or production rollout until a meaningful repeatable win is demonstrated.

## Round two result / TOR-ALGO-05 continuation

Exact head 9a493006, run 48990443077, job 150683496455, artifact 16623227715:
15,408 logical requests, A5B 5,136/5,136 successful, no misses in stable
warm load, timeouts, errors or ordered result mismatches. At 1M / 24 clients
A4/A5/A5B throughput 136.19/122.96/186.03 req/s, p95
223.295/478.982/162.338ms, p99 261.903/593.469/192.424ms.
A5B throughput +36.6% and p99 -26.5% vs A4 on this profile.
At 1M/8 forced generic A4/A5/A5B 150.15/55.59/219.17 req/s.
A5B is slower at some small-candidate profiles: do not infer a universal win.
These numbers are from completed job logs, not a new verification of ZIP hash.

Next diagnostic stage keeps the exact measured A4/A5/A5B SQL unchanged and
adds a nonblocking transaction-level advisory lock for one refresh writer,
bounded diagnostic refresh statements (2s statement/75ms lock). Explicit
psql barriers exercise duplicate writer skip, uncommitted replacement,
campaign pause committed while the rebuild sees an older epoch, stale
publish rejection, rollback, and a real pause between separate A5B gate/card
statements in a repeatable-read reader snapshot. Fresh requests must use A4
until a current rebuild publishes. No production changes.

On 1M / 10k campaigns / 3k winners per slot compare 24 persistent readers
with and without repeated background refresh of the same stable fixture.
Each group has 1,152 requests and the exact existing independent oracle.
Record writer timings, failures and completed attempts, and read latency
and throughput. No dropped/hidden failures. At least two completed
refreshes are required; any reader timeout, mismatch, cache miss or
background refresh error fails this diagnostic. This is not a test of
sustained concurrent campaign mutations at scale, and not a production
refresh scheduler. Cache installation and refresh still use the isolated
CI owner; least-privilege production role and recovery remain unimplemented.

## ALGO-05 round one result and demand-only refresh

Run 48991105135, exact head 3774ccb7, job 150685596763, artifact
16623484671: all deterministic interleavings passed. Aggressive forced
rebuilds were rejected: 16 builds, median build 1258.673ms; 24 readers
without/with refresh 187.76/65.11 successful req/s, p95 178.498/559.298ms,
0/2 reader timeouts, no incorrect rows. A rebuild every 100ms is a stress
case, not an acceptable production scheduler.

Add demand-only refresh: acquire the nonblocking transaction lock then
recheck generation and time boundary in the same repeatable-read
snapshot. A valid snapshot causes rollback without candidate or state
writes; an invalid snapshot is rebuilt, and concurrent invalidation
still makes an older committed build unusable. Force refresh is retained
only for the deterministic stress harness. Repeat explicit races.
At 1M books, compare 24 readers with no worker, aggressive 100ms
validity polling with no rebuild, and a single non-winning duplicate
campaign pause immediately before load, with one demand-driven rebuild
at the reader barrier. All three groups have 1152 requests, retain every
failure, count hits/misses, writer results and latency. Stable polling
must perform zero rebuilds; the one-invalidation run exactly one. A
fallback miss is valid during an invalidation, but timeout or any
incorrect ordered result is not. Keep A4/A5B SQL unchanged. No production
scheduler, new cache storage, migrations, role change or VPS load.

## ALGO-06 — per-key winner projection (A6)

ALGO-05 demand-only run 48996085968: stable polling 46 checks, 0 rebuilds,
1152/1152 correct, 117.28 req/s vs 134.55 no worker. One non-winning
mutation produced 192 global misses and 15 reader timeouts. Reject A5B
production rollout. A6 removes the global invalidation dependency.
Epochs and winner snapshots are keyed by (slot,book_id). Changes record
only affected key generations in the same mutation transaction. Snapshot
rows hold generation, exact validity window and one winner or empty
sentinel, never title/access/reader data. On a read, valid keys use their
snapshot, stale/new/expired keys select the current winner from live
campaigns through a per-key LATERAL LIMIT 1. The rest of exact A4 (ACL,
host guard, rotation, receipt, limits) is unchanged. Scheduled starts
and ends do not require a global rebuild. Bounded refresh transactions
write only dirty keys under a single-flight lock. An old generation
cannot authorize stale cached rows.

Diagnostic-only partial index on active (slot,book_id,priority DESC,id)
supports dirty lookup. A4 is measured on the same index to avoid
attributing index improvements to caching. Test unbuilt, rollback, new
key, pause, independent slots, two writes around old refresh publish,
worker exclusion, exact time boundaries, held book and revoked session.
Use independent fixture oracle for 100k and 1M comparisons (1/8/24 clients);
keep one hot duplicate key dirty for entire 24-client and forced-generic
8-client runs, then repair exactly one key and repeat. Require zero A6
timeouts/errors/mismatches and EXPLAIN fallback loops limited to dirty keys.
Record build costs. No runtime/migration/role or VPS changes. This is a
new candidate, not an accepted optimization. Key retention/garbage
collection, multi-key writer contention, production permission model,
initial rollout and sustained mixed writes still need separate evidence.

## ALGO-07 — mass invalidation and retired-key retention

ALGO-06 exact head ae8caa91, run 48998344291 passed 11 contract checks
and 5,856/5,856 A6 requests, no wrong rows or timeouts. At 1M books/24
clients A4 84.10 req/s vs A6 104.99, dirty key 99.31. Exact A6
reader query remains unchanged. This round adds a new balanced
duplicate fixture (10k assignments/3k keys per slot) to exercise
real winning-campaign pauses. Use four concurrent writers in batches
of at most 32 disjoint keys, 750/75ms limits, no retry. Increase
dirty keys from 30 to 300 to 3000 in one slot; preserve all other
slots, hold keys dirty throughout 1,152 requests per variant/profile,
measure A4 with the same fixture/index and A6, compare each result
with the independent oracle updated only from committed mutations.
Warm/30/300/3000 paired profiles plus repaired A6: 10,368 logical
requests. Restore at most 128 keys per maintenance transaction;
require exactly 3000 repaired and unchanged logical row counts.

Add a bounded retired-key janitor (at most 512 keys) for keys without
any active present/future campaign. It takes the same maintenance
advisory lock as refresh, locks epochs with SKIP LOCKED, rechecks
active future/live campaigns in a separate READ COMMITTED statement,
then deletes snapshot and epoch together. It never deletes campaigns,
command/audit history or user data. Use a non-reused sequence for
generations so recreation after retirement cannot alias an old epoch.
Test future-only keys retained, exact results after retirement, real
reactivation, concurrent writer lock skipped, committed activation and
mutual exclusion with refresh. Prior A6 small-fixture checks rerun.
Logical row count stability is not a physical table-bloat measurement.
Bulk scheduled boundaries, GC-first concurrent activation, prolonged
mixed writes, vacuum/storage and production grants still require
separate evidence. No production SQL/migrations or deployment.
