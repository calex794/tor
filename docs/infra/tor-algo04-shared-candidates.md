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
