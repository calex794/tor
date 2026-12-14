# HOME-PERF-30: research and falsifiable hypotheses

Evidence-only branch. No merge to main, no VPS action. Prior HTTP thresholds remain unchanged.

## Research

- T-Bank, Custom- and Generic-plans: https://habr.com/en/companies/tbank/articles/880590/
- PostgreSQL PREPARE: https://www.postgresql.org/docs/18/sql-prepare.html
- pganalyze, ORDER BY + LIMIT plan selection: https://pganalyze.com/docs/query-advisor/from-insight-to-conclusion
- PostgreSQL ordered indexes: https://www.postgresql.org/docs/18/indexes-ordering.html
- PostgreSQL partial indexes: https://www.postgresql.org/docs/18/indexes-partial.html
- PostgreSQL EXPLAIN: https://www.postgresql.org/docs/18/sql-explain.html
- Pool contention and tail latency: https://habr.com/en/articles/1085336/
- PostgreSQL statement and wait statistics: https://www.postgresql.org/docs/18/pgstatstatements.html and https://www.postgresql.org/docs/18/monitoring-stats.html
- AWS cache stampede: https://aws.amazon.com/caching/best-practices/
- k6 dropped iterations: https://grafana.com/docs/k6/latest/using-k6/scenarios/concepts/dropped-iterations/

## Hypotheses

H01: generic prepared plans substantially degrade M9b and REC. #1853 shows slower isolated execution and HTTP throughput, but forcing custom globally also failed. Reject global tuning as a release fix; seek bounded, stable query shapes.

H02: M9b hydration unnecessarily joins broad relations instead of driving index probes from <=512 IDs. Test original vs ID-driven LATERAL vs ID-driven plus per-book campaign winner. Keep exact live ACL, Hide, campaign priorities/receipts and time fields.

H03: REC preference joins before ORDER BY LIMIT cause unnecessary work. Compare original vs correlated preference lookup vs exact filtering and top-K before revision hydration. Never LIMIT before Hide/ACL. Fixture uniqueness checked; production schema and adversarial access acceptance remain required.

H04: pool waits and background tasks consume the remaining HTTP budget. Next separate acquire vs execution vs application CPU; use pg_stat_activity wait samples and per-statement execution/planning/WAL counters. Separate FLOW pool only at equal total connection budget; preserve durable loss/coverage accounting. Do not equate issued proofs with persisted opportunities.

H05: global revision invalidation still requires full capture and triggers fallback/missing sections. Separate candidate freshness from live authorization; use a transactional per-key change journal, exact generation/dirty overlays, and independently compare concurrent inserts, holds, campaign changes and rollback. Never publish unauthorized stale books.

H06: measurement bias from shared runner and k6 VU allocation. Repeat equal-duration controls on each runner, alternate order, retain dropped iterations and monitor app/DB/load-generator CPU. Do not raise accepted latency or hide dropped arrivals.

## Experiment E

Two disposable PG18 fixtures (100k, 1M). No HTTP server in this experiment. Seed the prior catalogue and add real hides of the newest 64 visible books for reader 1. Exact baseline SQL is extracted from branch source; candidates are test-only. Three plan modes, eleven parameter cases per mode, three variants per query family, nine measured repetitions per variant (891 measured EXPLAINs per scale (594 candidate executions plus 297 baseline executions)). Six extra warm executions plus first result extraction per statement allow auto plan switching. Same read-only repeatable-read transaction for each paired case; rotate/reverse execution order. Compare all returned fields, order for REC and multiset for hydrate, including invalid session binding, absent actor, hidden recent books, duplicates and empty IDs. Capture prepared-plan counters, medians of planning/execution/total, maximum and buffer accesses. No claim of production speed, and no global plan override. Only choose a candidate if parity is exact and measurements consistently improve the affected cases, then test through actual HTTP with FLOW enabled and full existing acceptance.

Limitations: synthetic basic-access catalogue, representative IDs rather than captured real selection, sequential SQL measurements rather than concurrent load, no proof of adult-grant/expiry/revocation transitions or full schema acceptance, two separate runners for different scales. No external new dependency.
