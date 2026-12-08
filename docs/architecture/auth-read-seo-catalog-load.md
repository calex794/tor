# AUTH-READ — catalog-scale SEO acceptance

The existing guarded DROP load fixture imports the real PACK catalog:
25,000 chapters on pull requests, 100,000 on main/push/schedule/manual
runs. After the original import timing and resource markers, the SEO
check reuses this disposable database and the configured loopback MinIO.

- Dense XML: test-only synthetic receipts with matching live metadata,
  exact ordered identity equality across all shards, no more than 10,000
  chapter URLs per shard, and existing four-second query deadlines.
- Real delivery: one durable leased refresh sharing the pool with the
  index, a dense shard and an ordinary 100-entry TOC; seven additional
  sampled actual verified PACK refreshes (fewer for tiny fixtures).
- Sparse / stale: intentionally mismatch every dense fingerprint, measure
  empty-index discovery and then a genuine first receipt with a stale
  tail; verify no hidden URLs. A book hold invalidates actual receipts.
- Preserve the original import-only timing/resource measurements; report
  SEO timings and real-delivery count separately. Synthetic rows exist
  only in a guarded disposable CI database and are never evidence of
  successful source delivery. The actual refresh receipts are separate.

No additional bulk import, production code change, feature activation or
migration. The test is not a full 100k remote render sweep, browser load
test, production egress measurement or multi-replica SLO certification.
The recorded timings must be reviewed before activation.

## 100k baseline and anonymous predicate optimization

The exact main post-merge run 47848924254 on 24396646 reported:
100,000 chapters in 200 import batches / 226.220 s; SEO index 3412 ms,
shard p95 376 ms, mixed 3397 ms, all-stale index 3675 ms, sparse index
3665 ms, sampled actual PACK delivery maximum 33 ms. The index passed
the four-second deadline, but has inadequate production headroom.

The follow-up removes the per-row session/account decision call from the
anonymous basic-tier SEO projection. All existing book/chapter gates,
current edition and evidence fingerprint, freshness, ordering, exact
high-water semantics and timeout are unchanged. The shared immutable
auth_read_guest_extent function remains the source of the policy extent.
A PostgreSQL truth-table test compares 13,440 combinations of valid,
invalid and NULL facts with the canonical decision for NULL digest.
The 500-chapter real matrix and catalog-scale fixture remain required.

This is a candidate optimization, not measured improvement yet. Review
25k PR and 100k post-merge timings against the baseline. Do not raise the
four-second budget or permit stale chapter links to pass. Further query
plan work may still be necessary. No migration or activation.
