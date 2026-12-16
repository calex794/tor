# DEAD-01A/B — salvage inventory and canonical cohort feasibility

Scenario F-12 / S046. Baseline 62b2b37b4f89f2e2ad1cdb123acda2d7e8226627. Owners C (canonical evidence), F (analytics), I (contract/wiring). Evidence only; no runtime reactivation, data access expansion, migration, production query, new API or deployment.

## Inventory and decision

| Historical implementation | Reusable idea | Existing replacement / remaining gap |
| --- | --- | --- |
| reading/repositories/returns_capture.rs, returns_books_capture.rs | Distinct UTC day, D1/7/30 cohorts | Old writes are retired. Canonical verified facts can support a narrower completion-return measure; not visits, guest retention or all reading. |
| reading/repositories/returns_maintenance.rs, returns_books_maintenance.rs | Mature windows, incomplete coverage is unknown | Reuse semantics; old worker and optional writes remain disabled. |
| recommendations/repositories/flow_funnel/{capture,actions,events,reconciliation,report}.rs | Stable attribution, replay, independent evidence, closed windows | FLOW exposure and canonical reading have independent counts; a linked funnel is not proven. FLOW-NEXT needs an accepted causal link before cross-stage conversion. |
| recommendations/repositories/feedback/{assignments,conversions,organic,observations,maintenance}.rs | Qualified versus unpaired clicks, bounded dirty-key projection | Existing exposure, source and canonical reports cover some measurements; do not restore retired writers or duplicate working rollups. |
| recommendations/repositories/feedback/sources.rs global_sources | Weighted ordered book transitions, bounded ranking | Different from an undirected co-reading count. Current metadata/manual model has no behavioral source. A future aggregate model requires a separate approved data-purpose contract and privacy/ACL/scale proof. |
| recommendations/repositories/feedback/sources.rs book_sources | Metadata/manual similarity | Already used by the current contextual model; keep. |
| historical report readers, retirement SQL and cleanup worker | Historical meaning, erasure and TTL | Still required. Do not remove while their contract is active. |

## First experiment: retained verified chapter-completion cohorts

A cohort unit is one account and one currently eligible public/basic book. It is anchored to the earliest retained **verified chapter completion** for that pair, not the earliest raw row, not a session or the first chapter of a book. A return is a different canonical chapter completion on the exact UTC cohort date + 1, 7 or 30 days. Multiple completions on the same UTC day count once; same-day activity does not count as a return. A horizon enters its denominator only when its whole day is closed before the exclusive cutoff. All pre-cutoff retained facts are considered for the anchor, including earlier history outside the cohort window. Missing/invalid proof is counted separately; the verified subset is never described as complete when gaps exist. No inference of total book completion, visits, humans, rereads, or absence of activity.

Test-only query and synthetic fixtures reuse the existing audience_pg canonical fixture, the approved public catalogue projection and the exact C completion/outbox predicate from audience/canonical/common.sql. The oracle is independently hand-counted; PostgreSQL execution uses the SELECT-only app role and non-UTC session timezone. Cases: UTC boundary, distinct day, paid/free evidence, wrong purchase proof, missing event, invalid early anchor, old cohort, immature/future horizon, other book, repeated read, proof deletion and catalogue removal. The output contains only horizon, mature pair count, verified returned pair count, and unmatched row count. The latter is a conservative diagnostic over retained eligible history, not a quantified coverage guarantee. No rates exposed and no new persistent data.

This feasibility query deliberately scans retained history for a single synthetic book; it is not a production-ready performance design. Before implementation: share the existing verified C evidence port rather than add duplicate authority rules; prove bounded plans for large/highly popular books, deletion and incomplete-history semantics, closed-window quality, privacy/small-cell policy, current author/administrator authority, and exact independent tests. Use the existing FLOW/REC retirement contract; do not bypass its PostgreSQL fences. General analytics authorization does not imply authorization for a new personal tracking purpose. No live queries in this package.

## Second experiment: directional book transitions

The retired global_sources() materializer used consecutive first book signals, 700 weight for transitions within 30 minutes and 210 for transitions within six hours, then normalized to 1000 and kept at most 20 per seed and tier. The live contextual builder explicitly calls only book_sources(), which remains required. Do not copy or reactivate global_sources() in production.

The test-only comparison uses the same canonical completion proof predicate as the first experiment, with earliest retained verified chapter completion for each account/book. The graph source window is half-open, and a pre-window first completion cannot be treated as new. Consecutive firsts are directional, not undirected common readers. Exact-time ties are excluded at either endpoint, repetitions are deduplicated, missing/unmatched proof disqualifies the synthetic account's chain, and public/basic eligibility is applied to both endpoints only after ordering so that a hidden intermediate does not invent a shortcut. Only aggregate edge, support and weight leave the query. The support floor of two is strictly a synthetic test value, not a product privacy policy. The fixed four-book fixture is the full synthetic catalogue, not a bounded arbitrary subset of production reading history. No customer data is queried.

The independent hand oracle checks 30-minute and six-hour boundaries, score normalization, low support, reversed direction, repeat chapters, ambiguous ties, out-of-window firsts, proof mismatch/loss, and hidden intermediates. This proves only feasibility if exact-head PG tests pass. Production would require an approved data-purpose contract, a policy for hidden/noneligible activity and small cohorts, bounded computation on the full relevant history, an independent ranking comparison, and live ACL/erasure rules. No activation, additional writes, API, worker or dependency.

## Acceptance and follow-up

Existing integration target: cargo test -p tor-reading --test audience_pg dead_01 -- --ignored --test-threads=1 (migrated disposable tor_ci). Exact-head CI is required; this file is not evidence that tests passed.

DEAD-01C: independently assess completion cohorts and aggregate transition candidates (support thresholds, no individual output, bounded scope) against existing reports. DEAD-01D: only approved, useful, measured features in the existing owner modules, not a second analytics subsystem. DEAD-01E: remove obsolete collectors/exports only after reachability inventory and historical-test/cleanup obligations are addressed. No removal or deployment in this slice.
