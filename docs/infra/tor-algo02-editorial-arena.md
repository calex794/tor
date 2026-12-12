# TOR-ALGO-02 — eliminate the second intermediate join (evidence only; never merge)

## Round 1 evidence (PG18.7)

#1796 exact 30991853, run 48980613897 / job 150652345835, artifact
16618819528, archive SHA-256 2f54bf145c3cbade21a7ea43d4b1f17b87fc0ca2360db97d9a5b5873c659a836.
680 executions, 620 ordered result checks matched independent fixture oracle,
420 timing samples, 60 separate EXPLAINs, zero SQL errors. A2 wins 13/15
timed workload medians, A1 wins 2. On dense100k guest featured, A0/A1/A2/A3
26.954/1.132/0.935/25.217 ms (psql elapsed); A0/A1/A2 hits 4787/24/16.
A1/A2 indexed lookups by candidate book id are proven in the measured plan.
However on mixed100k guest chapter A1/A2 4.030/5.863 ms; A2's remaining
nested loop rejected 88,508 intermediate pairs (plan); do not ship A2 by wins.
A3's ordinary planner-selected join still scans the catalog; remove from
round 2. Round 1 uses freshly ANALYZEd synthetic data and warm repeated
prepared queries; it does not reproduce the old 411 ms SQL or historical
timeout, production latency, concurrency or cold cache.

## Round 2 candidates

A0, A1 and A2 are byte-for-byte copies of round 1's manifest. A4 carries
winning assignment identity, revision, priority, slot and book id through
the same LATERAL visibility lookup (exact unchanged ACL predicates). Do not
join visible ids back to deduplicated campaigns. Optional host is an explicit
separate row, excluded from promotion; host visibility is still required.
Same chapter-end genre/tag guard, exact dedup tie-break, priority ordering,
cohort rotation and 4/40 caps. No new indexes, planner flags, runtime or
schema changes.

## Matrix and acceptance

Six fresh actual migrated PG18 databases: 1k control, 100k dense/mixed/unique,
1m dense and 1m 10k campaigns/3k distinct books per slot. Four slots. Five
timed workload cases per profile (guest featured/strip/chapter, signed-in
featured/strip), 15 timed samples per variant per case, rotating order,
one warmup and separate EXPLAIN ANALYZE. 1,800 timing samples planned.
13 scenarios per profile (78 total), independent ordered fixture oracle;
new expired session, promoted host, hidden host tests. Existing revoked
session, elevated grants, unknown metadata, genre/tag guard and 4/40 caps.
All queries in each paired case share one read-only repeatable-read
transaction and one time bucket. No retries, 750/75ms limits unchanged.
Record baseline timeouts at scale; any candidate error or mismatch rejects
the experiment. psql timing includes client overhead; EXPLAIN execution
timing and buffer counts are separate. No p99 or concurrency claim. No
production, S3, deployment, live identities, raw PostgreSQL log artifact.
Never merge the diagnostic-only workflow. Exact-head functional CI for
a later narrowly scoped fix remains mandatory.
