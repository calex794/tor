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
