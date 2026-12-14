# MATRAS-11 — compact index and actual PostgreSQL journal

Evidence-only child of #1886. Never merge diagnostic files into main or relax workflow allowlists. No production query, ACL, migration, serving code, dependencies, VPS or feature flag changes. #1887 RSS is an independent sibling; no need to make this database witness depend on the profiling harness. #1886 and #1887 specialized CI were queued when this experiment started. Neither is assumed accepted.

## Prior evidence

#1873 (exact head 39a42e17d02caccdfb5b6171c0bd970dc80ab3f5) passed the actual PG18 journal/immutable cumulative-block bridge: 20 cases per scale, final estimated 113,681,496 bytes at 1M, over the 64 MiB generation cap. #1882/#1883 passed synthetic whole-index/compact comparisons on both scales. #1883 peak compact generation estimates at 1M were 56,802,618 / 61,250,432 bytes on balanced/all-basic fixtures; these are not actual DB capture or RSS. #1886 introduces fused source replacement but has not yet passed its targeted CI.

## Experiment

Reuse #1873's disposable PostgreSQL 18 workflow, role guards, fixture, retained 64-revision journal and exact key-driven SQL. The existing base contains delta_install.sql; no production migration edits. The diagnostic install runs only in tor_ci as tor_migrator after seeding. The consuming test runs as tor_app. Existing live authority, token validation, hydration and verification are unchanged.

Same read-only repeatable-read transaction for token, journal floor/continuity/barrier/aggregate check, bounded changed-row capture, and independent full source read. Limit 1024 distinct keys; if revision history is missing, a barrier appears, too many keys accumulate, or the time window expires, use independent full rebuild. A missing changed row means delete. The cap of 1,001,000 source rows applies to initial, delta and recovery paths. No full-source scan in the measured delta path; the full read is an explicit separate oracle outside delta timing. No production latency claim.

Compare two compact candidates: original two-pass packed source and fused packed source. Both use the same secondary index logic and identical SQL edits. Initial/fallback generations may share the same root because the build representation is identical. Five counterbalanced timing repetitions per delta arm; record SQL/token/plan durations, separate CPU update medians, fallback rebuild duration, entries/nodes work proxies. Compare all fields of all source rows and complete ordered membership of all 11 indexes. Compare exact ordered selection with independent dense RankedIndex and compare book/campaign map with choose(). Verify live hydrated rows with existing authority under guest, valid and invalid sessions, adult/pro grants, Hide; compare original SQL on selected cases. Confirm both old roots retain selection and edited payloads; expired tokens rejected even when retained. No-op deltas allocate zero fused tree nodes.

20 refresh scenarios per scale (40 total): initial, metadata, ordering, hold/unhold, tier, audience, 64/512/1024 edits, rollback, live grants, new high ID insertion/deletion, aggregate overflow, barrier, evicted history, recovery, actual campaign expiry with unchanged revision. 18 explicit ordered/dense selection cases per refresh per arm, plus live authority checks. Require single-generation modeled bytes <=64 MiB for both candidates; log old/new deduplicated pair bytes separately. This is a modeled generation guard, not an RSS cap. The test deliberately runs both candidates and the full oracle in one process, so cannot establish isolated memory usage. #1887 supplies separate physical memory evidence if accepted.

## Acceptance

Both scales must pass exact source, membership, ordered selection, authorization/hydration, bounded delta and fallback parity. Reject candidate on budget failure rather than weakening the existing cap. Real concurrent writers, journal production migration and role enforcement, runtime publication and sustained FLOW-on HTTP acceptance are subsequent gates. No rollout or throughput claim. Targeted Rust/PG CI pending.
