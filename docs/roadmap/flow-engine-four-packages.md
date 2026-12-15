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
- [ ] Installed additive schema, atomic bounded reservations, durable receipt
  and exact per-key UTC rollups, independent worker and expiry recovery.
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
