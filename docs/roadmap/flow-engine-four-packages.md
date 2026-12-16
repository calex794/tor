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
- [x] Mixed editorial admission, supervised worker, default-off managed shadow,
  bounded 181-day aggregate pruning guarded by the oldest retained page.
- [x] Real web issuer/collector and browser wiring on existing public observation
  routes; live ACL/Hide/editorial policy and existing epoch fences.
- [x] Bounded read-only closed-hour key diagnostic: equal-semantic counts,
  missing keys, settled state and separate replay/duplicate-bit metrics.
- [x] Durable matched-cohort expiry diagnostics, explicit missing/boundary
  classification, admin closed-hour panel without changing existing reports.
  Exact production coverage is not yet demonstrated.
- [x] Complete real Chromium-to-PG evidence on the supported public surfaces,
  transactional fault/rollback, bounded backlog and capacity reconciliation
  tests (accepted on adb603a4). Exact-head CI must be repeated after sync.
- [ ] Merge ENGINE after renewed exact-head acceptance. Hard process death
  under sustained load is explicitly a SCALE acceptance gate, not waived.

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
mandatory hard server-process termination during sustained mixed traffic,
including committed-but-unacknowledged receipt delivery, pending projection
and capacity reclamation. Restart with the same durable database and key
configuration; verify receipt replay is idempotent, accepted work drains,
reservations reconcile, no accepted evidence is lost or double-counted, and
latency/backlog recover. Record actual fault timing and recovery measurements;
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
unchanged. Mixed/editorial manifests use a transactional campaign check and the managed
web editorial enable switch for new admissions. Exact committed replay is
immutable. No live report switch or deployment is included.

The grouped rollup now uses bounded arrays and one SQL upsert for opportunities,
one ordered-lock SQL mutation for event/expiry deltas, not one round-trip per
card or aggregate key. Installed tests include real organic rights, duplicate
requests, key rotation, exact grouped counts and a historical expired pending
receipt which cannot be reaped until projection. Full CI is still required.

## Managed shadow configuration (default off)

`TOR_FLOW_COMPACT_SHADOW_ENABLED=1` is the only explicit enable value. The
managed bootstrap requires the installed migration and 16 capacity shards.
`TOR_FLOW_COMPACT_ACTIVE_KEY` is a nonzero key id, colon, canonical unpadded
base64url 32-byte secret. Optional `TOR_FLOW_COMPACT_PREVIOUS_KEY` has the same
format and a distinct id; keep it through the receipt grace of existing pages.
No key value is logged or supplied by defaults. Invalid configuration or absent
schema leaves legacy collection active. HTTP shutdown drains the independent
compact worker before retiring the legacy epoch; lack of acknowledgment is
logged, not counted as coverage. With the shadow disabled, retained work is
preserved for the next enabled worker (graceful shutdown drains accepted work).
The public route allowlist covers home, catalog/search, book detail and the
existing free-reader card renderer; only matching trusted legacy roster entries
are signed. The marker may fail closed without losing the legacy HTML or JSON
path. No private/paid/admin scope is added. No new identity fields.

The 181-day cleanup is bounded to 1000 aggregate keys per transaction and cannot
prune a bucket still needed by any retained page. The closed-hour diagnostic
checks at most 128 explicit books in one read-only repeatable-read snapshot. It
compares opportunities/rendered/views/clicks/expired-unobserved per key and
reports missing keys and distinct replay metrics. Empty or settled data is not
proof of equal coverage. Shadow opt-outs, independently timed issuance and
transport failures mean that whole-site totals cannot yet certify parity.

## Matched cohort diagnostics (implementation, acceptance pending)

The shadow renderer now registers the same occurrence roster and a bounded
list of independent legacy proof digests in the compact issuance transaction.
There is no user/session/browser identifier and no bearer token. A single
statement-level legacy expiry hook captures final bits from actual expired,
metadata-matching legacy proofs in the deletion transaction; it skips locked
links rather than waiting on the compact finalizer. This adds an indexed
shadow-table check to legacy expiry even when the shadow is off. Its overhead
and lock behavior must be included in SCALE. No legacy admission or report
counter is changed. Compact reaping compares each paired occurrence before
atomically rolling up the cohort and deleting all links with the page.
Uncaptured legacy final state is missing, a different UTC hour is a boundary
mismatch; neither is imputed as zero. Mismatch counts compare the individual
final rendered/viewed/clicked bits, not just totals that could cancel out.
The 181-day bounded retention also covers shadow cohort aggregates. The
read-only capacity audit compares all 16 reservations with actual page cards
and unapplied receipts in one statement. It never silently repairs evidence.
The closed-hour cohort query compares only explicit book IDs, reports the
legacy opportunity denominator separately, and does not claim whole-site
coverage, empty-window parity, or a zero missing-callback rate. A committed
registration is not proof of delivery to the browser. Actual report rendering,
real-browser matched scenarios and transactional fault injection were
accepted on adb603a4; exact-head CI must be repeated after sync. Hard process
death during sustained load remains a mandatory SCALE gate. The shadow remains disabled by default.

The existing administrator exposure report includes an optional compact-shadow
panel for one older completed UTC hour and the current page's book IDs when
no placement filter is active. It shares the existing request deadline,
reports unavailable or unsettled evidence explicitly, and does not change any
legacy totals. The isolated REC browser harness starts a separate managed
shadow-enabled server with a generated fixture key, runs real Chromium on a
single-book search result (no-JS and actual DOM/view/navigation-click), and
checks both journals and their exact temporary linkage. The old browser suite
remains default-off. This is code/test wiring, not a passing acceptance result.

## ENGINE closing acceptance

Exact head de7b9172 passed all 6 workflows, 25/25 integration jobs; the
current real Chromium and specialist logs contain FLOW_ENGINE_BROWSER_OK
including a committed view with a dropped response, byte-identical retry,
one durable receipt and unchanged unique counts. Installed PostgreSQL
executed all four engine/cohort regression tests. The remaining coverage
is bundled into this same PR: assign immutable HTML occurrence ordinals
independent of server render order and browser shelf reordering; verify
real public home, book detail and free-reader placements through both
collectors in the existing editorial browser suite, and private-reader
exclusion. The bounded worker test forces a late capacity lock failure
and verifies complete rollback, then drains a nine-receipt backlog in
8+1 transactions. Exact head adb603a4 passed 6/6 workflows and 25/25 integration jobs; the
public-surface, browser and fixture-reconciliation acceptance markers were
observed in two independent job logs. Revalidate on the synchronized head.
Hard process termination under sustained load has not been demonstrated;
SCALE must exercise it before RELEASE. No production enablement, historical
data deletion, or new workflow.
