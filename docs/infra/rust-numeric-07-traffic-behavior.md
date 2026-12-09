# RUST-NUMERIC-07 / RIL-07, FLOW-02, FLOW observed: Traffic Behavior

Original Production audit run 48298878880 / artifact 16282826115.
Base main 0e3815d4542ca1f183982288da3a34d6c14320c6 (Cargo resolver 3).
All 75 original numeric diagnostics classified; 65 source paths including
inline tests, ten separate test positions. No overlap with #1685, #1687,
#1689 or #1690.

| Path under crates/traffic_behavior | Prepared | Retained |
| --- | ---: | ---: |
| src/domain/observed_flow.rs | 0 | 10 |
| src/domain/paths.rs | 0 | 1 |
| src/domain/paths/tests.rs | 0 | 1 |
| src/domain/rollup.rs | 0 | 26 |
| src/domain/tests.rs | 0 | 1 |
| src/repositories/audience.rs | 2 | 0 |
| src/repositories/audience/observed.rs | 2 | 0 |
| src/repositories/postgres.rs | 1 | 0 |
| src/services/audience.rs | 2 | 2 |
| src/services/observed_audience.rs | 3 | 0 |
| src/services/observed_audience/tests.rs | 0 | 6 |
| src/services/paths_worker.rs | 1 | 0 |
| src/services/recorder.rs | 1 | 0 |
| src/services/recorder/drain_tests.rs | 1 | 0 |
| src/services/recorder/flow_health.rs | 3 | 2 |
| tests/flow_audience_pg.rs | 0 | 5 |
| tests/ril_rollups_pg/health/retention.rs | 0 | 1 |
| tests/ril_rollups_pg/observed.rs | 0 | 4 |
| Total | 16 | 59 |

## Changed

Check the hour-count SQL parameters before starting either read-only
snapshot. Keep the existing 1/7-day batch-persistence and 1/7/30/90-day
observation windows, and exact adjacent complete UTC hours. Compute
expected epoch positions with checked signed conversion, multiplication
and addition. Existing invalid/missing/duplicate row handling and
overflow rejection are preserved. Missing rows remain unknown, not zero
traffic. Keep DST repeats separate, no personal identifiers or new data.

Use checked conversions with the same saturation semantics for discarded
observation counts stored in bigint and monotonic uptime milliseconds.
Test clock conversions and monotonic subtraction explicitly; retain the
existing clock-margin, lease cap and loss handling.

## Retained with checked invariants

All 26 rollup casts and five production observed-flow casts are bounded
by fixed arrays (maximum route index 14; status 5; latency/gap/source 3;
flow surface 4) and a per-cell cap of one billion. The other five
observed-flow positions are fixed epoch/capacity fixtures. Add
compile-time guards for SMALLINT indices, BIGINT cell capacity and u8
path length; no additional fallible conversions on the aggregation hot
path and no data-layout change. New unit test checks maximum rollup
cell export in all four row families. The 32-event path ring remains
bounded; two 10,001-subject synthetic loops have fixed small indices.

Retain the two audience unit-test casts, six observed-audience unit-test
casts, and bounded flow clock test offsets; their input ranges are
explicitly constrained to approved periods and small fixed fixtures.
The nine separate integer test positions use 1/7/30/90-day periods,
bounded hour indices and explicitly enumerated SMALLINT test values.
One DB-time f64 comparison in the retention test is approximate and
only tests a nonboundary time (not a financial or exact count oracle).
No new suppression.

New extreme-epoch unit control checks all 4,320 rows at the largest
aligned i64 hour and rejection near i64::MIN. Existing PostgreSQL
rollup and audience tests continue to cover retention, exact periods,
unknown vs zero, and timezone/DST. The extreme epoch case is a pure
arithmetic fixture, not a supported PostgreSQL timestamp range claim.

No SQL, schema, API, privacy policy, dependency, data-layout or
configuration changes. Local compilation and rustfmt not verified.
Require Repository rules, Integration CI and relevant real PostgreSQL
audience/rollup regressions. No merge or deploy. Existing Notion
registry status not updated in this slice.

Global original numeric inventory after this package: 696/931
classified, 335 prepared corrections (202 merged at #1683 checkpoint,
133 pending), 361 retained, 235 not yet reviewed. These are original
diagnostic coordinates, not proven defects or measured lint reductions.
