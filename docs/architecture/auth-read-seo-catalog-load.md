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
