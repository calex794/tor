# HOME-PERF-25 sustained HTTP diagnostic

Stacked on the functionally accepted #1840 cecf8057 (6/6 workflows,
25/25 Integration; old 40P01 reproduced and actual repaired repository
passed). Retention #1848 has its own independent formatting retry.
This branch is evidence-only. Do not merge any activation switch,
instrumentation, workflow or test fixtures to main.

Use the actual opt-in M9b Cache, E1 installed migration, G0i and R5
already accepted, unchanged H0 SQL fallback, A4, original web deadlines
and normal application pool. Each job has isolated PG18 and tor_app.
100k / 1m books, 10k campaigns, 500 real synthetic sessions, 30k first
release facts; independent eligibility, release and ordered REC oracles
from the previously measured #1813 harness. Every HTTP response checks
complete 40-card mixed shelf, campaign/ACL, 12 release books and exact
REC panel, 50% guest / 50% logged in. Separate process per stage:
old-SQL control (4 requests), 25 RPS 15s ranked warm, 100 RPS 300s
ranked steady, 100 RPS 300s ranked with relevant writes.

Mixed writer commits visible title edits and every fifth iteration
changes created_at on an already held book. Assert metadata does not
invalidate, relevant write advances E1 exactly once. This preserves
the static HTTP oracle; not an author-publication or changing-visible-
membership stress test. Record actual committed counts. No production
database or live endpoint, no timeout increase.

Count actual successful candidate reads vs SQL fallback starts,
successful/failed refreshes, build elapsed time, HTTP p95/p99 and
sampled process RSS. Path hits are not per-response proof; cancelled
requests may lack a path outcome. Full pages, zero dropped arrivals,
zero authority/oracle errors, actual M9b hits and committed mixed writes
are required for ranked stages. SQL control is comparative evidence only.
A failure at 1m is capacity evidence, not a reason to weaken timeouts.
No sustained performance claim before CI results. Peak capacity ramp
and deployment remain separate.

## HOME-PERF-27: measured failure and bounded recovery screen

Run 49174971247, parent 2a5820f8. Both 300-second scales failed.
100k steady: 29,970 full / 29,977 attempted, 23 dropped, p95
114.892 ms, 99.899 full RPS, peak RSS 46.914 MiB. Mixed:
14,798 full / 29,847 attempted, 154 dropped, p95 1473.356 ms,
49.165 full RPS, 52 successful rebuilds, 1507 fallback starts,
737 REC oracle errors, 260 metadata / 52 relevant commits,
RSS 90.902 MiB. No reported mixed ACL/duplicate or release errors.
1m steady: zero full / 25,532 attempted, 4469 dropped, p95
2641.716 ms, 234 failed refreshes, 13,488 fallback starts.
1m mixed: zero full / 25,468 attempted, 4532 dropped, p95
2616.652 ms, 231 failed refreshes, 13,491 fallback starts,
253 metadata / 50 relevant commits, RSS 87.070 MiB.
The actual SQL timeout logs include the full snapshot capture
and expensive live fallback. This is not a successful load test
and does not establish that the pure M9b selector is the bottleneck.

Screen B: keep exact snapshot SQL, epoch and ACL. Give only the
detached snapshot capture a 5s statement timeout (previous 750ms).
Log capture duration, row count and SQLSTATE without SQL data.
No increase to HTTP deadlines, authority, hydrate or original
fallback SQL limits. After a ranked miss, allow at most 100ms
waiting for an active refresh, outside a DB checkout. Retry the
authoritative ranked read once. Permit only one expensive fallback
per cache; the detached task owns the permit through SQL completion
even if the HTTP caller is cancelled. Other misses fail closed,
never serve stale generations or suppress missing-page failures.
This is a diagnostic hypothesis, not a production policy.
The same shared application pool remains; no added DB connections.
Log rejections separately. Capture cold refresh evidence before
steady traffic. Repeat the same 100k/1m oracle and writer mix for
60s per 100 RPS stage to screen recovery; keep strict completeness
and correctness gates. A passing short screen is insufficient for
promotion; repeat the full 300s before production acceptance.
No merge to main, no VPS changes.

## HOME-PERF-28: FLOW paired isolation (diagnostic only)

The four jobs use independent PG18 fixtures (100k/1M x FLOW on/off). The only
intentional runtime difference is the existing TOR_FLOW_OBSERVATIONS_ENABLED
switch. No production change, pool-size change, weakened ACL, recommendation
oracle, timeout or threshold change. Compare equal phase, catalogue size and
cohort; this is a one-replicate screening experiment, not a capacity claim.

The proof attribute counts contain no token contents. DB counts are sampled
before startup, after warmup and after server stop; net opportunity/row
changes include warmup and any drain, not a precise in-window write rate. The
positive warm control must emit proofs and persist opportunities; the off
arm must have neither proofs nor FLOW rows. Every phase is retained before
strict original gates run. An off-arm improvement cannot justify shipping
without FLOW; any proposed isolation/batching fix must preserve durable
coverage, counters, privacy and shutdown semantics and pass FLOW-on trials.

The 60-second run is screening; the original five-minute release gate remains.

## HOME-PERF-29: SQL plan and cohort isolation (diagnostic only)

Three independent PG18 1M fixtures, FLOW off: auto, force_custom_plan and
force_generic_plan, verified as the disposable tor_app role default before
server startup. The role-level setting affects all its prepared queries;
this is a diagnostic intervention, not a proposed production configuration.
Separate guest-only and member-only 50 RPS stages match the per-cohort
arrival rate of the 100 RPS mixed stage. Retain all original correctness
oracles and thresholds; neither FLOW nor ACL may be disabled in production.

After HTTP runs, inspect exact M9b hydrate and REC catalogue SQL in separate
read-only prepared-statement EXPLAIN ANALYZE BUFFERS SETTINGS sessions with
forced custom/generic plans, guest and synthetic authenticated bindings.
The 512 hydration IDs are a deterministic representative batch, not captured
actual M9b output; plans do not establish end-to-end equivalence. The REC
statement is extracted from the production Rust source, not a rewrite. Probe
errors are preserved as evidence, and all eight probes are attempted. Plan
probes run after timed traffic to avoid contaminating HTTP measurements.
Single-run cloud variance and fixed phase order remain limitations; no merge,
no VPS activation, and no production role/pool/timeout changes.
