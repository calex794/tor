# TOR-ALGO-01 — evidence-only editorial SQL arena (DO NOT MERGE)

The Big wAIve transaction-ordering experiment and LABO methodology motivate exact
contracts, multiple candidates, common fixtures and separate timing/evidence.
This branch does not modify production SQL, Rust, schema, locks, timeouts,
dependencies, original tests or required job graph. It must remain unmerged.
#1794 remains the separate candidate for normal acceptance.

## Candidates

- A0: exact SQL extracted from serving.rs at 5ffcaa4cdd493b2b104a629ef17cd42f0f3cfa85.
- A1: exact SQL extracted from #1794 at 5fa062d9929df81fa435b669054116f67d19adec.
- A2: A1 plus early DISTINCT ON(book_id) by priority DESC, id.
  Active-window and slot filtering precede deduplication. The remaining
  visibility, hidden-book, host and genre predicates are book-level, not
  assignment-level. Carry winning campaign id and revision exactly.
- A3: A1 but ordinary join to the security-barrier visibility view, without the
  lateral OFFSET 0 fence. The PG planner can choose its own join strategy.
  This is not a forced Hash Join. No planner GUCs are changed.

The JSON manifest pins source Git blob hashes and full query text. The runner
checks A0 against the actual checked-out source and refuses drift. No indexing
or statistics experiment yet, except identical ANALYZE after deterministic seed.

## First slice

Five fresh migrated PG18 databases: 1k/10k/100k catalogs, 129/180/1000 active
campaigns **per slot**, 2/180/300 unique promoted books, skewed and no-duplicate
cases. Four slots. Extra paused/draft/ended, expired and future assignments.
Actual books view, users, sessions, elevated grants, preferences and editorial
authority triggers. Direct synthetic serving fixtures do not recreate command
and audit history; normal PG integration tests remain separate.

Ten cases per profile; check exact ordered campaign ID, revision, book ID and
title against an independent fixture oracle (not just A0). Guest, member,
hidden and expired preference, adult/pro, revoked session, held/missing-visible
host, genre/tag guard, home rotation and 4/40 caps. For timing cases, use the
same repeatable-read read-only transaction and stable now() bucket for all
variants; use actual PREPARE/EXECUTE with auto plan selection, one warmup, seven
timed runs, rotating variant order, and one separate EXPLAIN ANALYZE/BUFFERS JSON
plan per candidate. Correctness-only cases have one comparison each.

Measure psql query elapsed (client + server/planning/network, NOT pure server
execute or whole-test time); report separate EXPLAIN Execution Time and buffers
with instrumentation caveat. Small sample: median/max, no claims about p99.
A0 timeout at scale remains evidence; candidates must pass correctness and
750/75ms limits. No retry. Unexpected SQLSTATE or any candidate mismatch/failure
rejects this experiment. Store full ordered synthetic results and plans.
No raw database log artifact. No concurrency/cold-cache benchmark yet, no claim
of production acceleration, no claim of historical #886 timeout root cause.

The branch-only diagnostic job is deliberately not in ci-required. Static
workflow policy may reject the additional job as in #1747; do not weaken rules
or merge it. Only use the evidence artifact to decide a narrowly scoped fix.
