# FLOW accelerated delivery: four packages

Base: accepted retention experiment #1916 (7/7 workflows, integration 25/25).
Actual 31-minute 900s TTL soak: 1860 issued pages, 931 reaped, 929 retained,
120900 card opportunities, no pending receipt or overdue page, exact live/final
counts, 17 automatic count-table vacuums. Final 10403840 physical bytes and
81306816 cluster WAL bytes. Low-rate diagnostic only; not a production budget.

## ENGINE — one draft PR, multiple logical commits

- [x] Compile canonical manifest, bounded frame and authenticated witness in the
  recommendation runtime crate, with OS random issuance and independent vectors.
- [x] Exercise those runtime primitives in the existing logged PG journal oracle.
- [x] Additive schema and organic repository: sharded reservations, immutable
  receipts, per-key UTC rollups, bounded projection and expiry reclamation.
  First installed-PG acceptance pending; no runtime connection yet.
- [ ] Mixed editorial admission, worker supervision, full expiry/rollback and
  capacity reconciliation; 181-day shadow aggregate pruning and reports.
- [ ] Real web issuer/collector and browser wiring, live ACL/Hide/editorial
  authority, existing epoch/coverage semantics, default-off shadow mode.
- [ ] Exact closed-window parity including replay policy and 181-day reporting.
- [ ] Complete browser-to-PG evidence, crash and backlog tests; combined CI.

An authenticated witness is not authorization. The current legacy collector
remains authoritative. No production route, DB migration or flag is switched
by the first commit. A receipt can be authenticated after expiry solely for
existing committed replay; new admission must be clock/epoch/authority fenced.

## INTELLIGENCE — prepare against stable ENGINE ports

Shared audience policy and eligibility: heartbeat, sessionization, HLL,
retention/cohorts, linked funnel/attribution, measured antifraud. Anonymous
exposure witnesses remain actor-free; any separate subject policy must be
explicitly approved, with retention/deletion and coverage limits. No implied
unique people from card counts or simple division of unrelated cohorts.
Existing consented visit and reading facts must be reused where applicable.
No business, billing or access authority inferred from browser reports.

## SCALE — common reproducible harness

Legacy vs engine exact counts and failure injection; 100k and 1M books;
mixed 100/250/500/1000/2000 HTTP RPS with explicit page/frame/card rates;
multi-TTL soak with CPU, memory, queue delay, disk, WAL and latency budgets.
Prepare harness before ENGINE completes; execute final acceptance on exact
combined head. No synthetic throughput presented as VPS capacity.

## RELEASE — guarded rollout

Feature flags and dark comparison, operational health/coverage, rollback,
gradual cohorts and separate history preservation. Recommendations and
reports switch only after measured parity and capacity. No deletion of old
data or collector before verified stable operation and rollback acceptance.
No per-substep PR; parallel independent work, logical commits, integrated
CI and evidence gates preserved. Long-running diagnostics stay opt-in.

## First installed journal contract (draft)

The 16 shards bound live cards at 100,000 total (6,250/shard) and pending
receipts at 65,536 total (4,096/shard). These are conservative disabled-pilot
bounds, not a measured final throughput setting. Per-page sequence bounds cap
retained receipts to three times retained card occurrences. New registrations
and receipts reserve capacity in the same commit; exact request retries do not
reserve or mutate counters. Lock page before shard. Projection applies at most
eight receipts per page transaction in durable admission ordinal order; it
folds per-occurrence masks into UTC hour/book/surface/campaign/slot keys. Exact
request replay is immutable, whereas distinct admitted batches can contribute
duplicate bits; do not call this exact legacy replay metric parity. Reap only
fully projected pages beyond explicit receipt grace. Report historical data is
unchanged. The repository currently rejects mixed/editorial manifests: the web
owner must connect and test real editorial authority before mixed admission.
The worker, runtime flags, full aggregate retention and release remain pending.

The grouped rollup now uses bounded arrays and one SQL upsert for opportunities,
one ordered-lock SQL mutation for event/expiry deltas, not one round-trip per
card or aggregate key. Installed tests include real organic rights, duplicate
requests, key rotation, exact grouped counts and a historical expired pending
receipt which cannot be reaped until projection. Full CI is still required.
