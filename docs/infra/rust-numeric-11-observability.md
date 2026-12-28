# RUST-NUMERIC-11 / I-09, RIL-10, S062: Observability

Original Production audit 48298878880 / artifact 16282826115.
Base main c8894ffdf41083d13fb3c39dd36e9204a80325c2.
All 35 original numeric diagnostic coordinates classified: 27 prepared
corrections, eight retained with rationale.

| Path under crates/observability | Prepared | Retained |
| --- | ---: | ---: |
| bin/trace_store.rs | 2 | 0 |
| src/repositories/sqlite.rs | 16 | 0 |
| src/repositories/sqlite/background.rs | 2 | 1 |
| src/services/lookup.rs | 2 | 0 |
| src/services/mod.rs | 0 | 1 |
| src/services/process.rs | 0 | 3 |
| src/services/publisher.rs | 1 | 0 |
| src/services/trace/background/lookup.rs | 3 | 0 |
| src/services/wire.rs | 1 | 0 |
| tests/store_sqlite.rs | 0 | 2 |
| tests/trace_store_daemon.rs | 0 | 1 |
| Total | 27 | 8 |

Check signed SQLite integer conversions for duration, SQL query counts,
elapsed times, span ordinals, search filters, archive counts, and
background lookup limits. Reject negative persisted metrics as invalid
rather than wrapping them into huge unsigned numbers. Existing wire
validation and SQLite CHECK constraints already constrain normal writes;
the corruption test is defensive fault injection, not evidence of a
production incident. Preserve transaction rollback, existing schema,
retention/row/file limits, exact search scope and unknown SQL evidence.

Check frame and reply lengths before narrowing to the wire's u32/u16/u8
fields. Preserve OBS1 and background protocol bytes, maximum root
frame size (192), eight SQL spans, one million observed queries,
24-hour duration bound, and 32 background items per page. No changes
to timeouts, capture/sampling, privacy or query count. The four retained
f64 conversions serve deliberately approximate Prometheus duration sums
and CPU timing/usage reporting, not exact stored evidence. Keep existing
rounding and finite-value checks. Three retained timestamp casts are
bounded by fixture ID ranges 32..35, 1..=150 and 1..=20; the retained
daemon fixture frame length is bounded by the 192-byte encoder. The
daemon test file also overlaps open #1699/#1704; no edits there.

Added tests for maximum valid duration, query and span counts,
out-of-range duration filters, six negative persisted metric variants,
and full background lookup replies with excessive match counts refused.
Only disposable SQLite files deliberately disable CHECK constraints
to inject bad rows. Production constraints stay enabled. Existing
SQLite/daemon/wire and full integration CI are required; no new
PostgreSQL or HTTP contract. No deployment, dependency, schema, SQL
statement changes or lint suppression. Local compilation and rustfmt
not verified; existing Notion registry not updated here.

Global original audit: 907/931 classified, 496 prepared corrections
(335 integrated at the accepted checkpoint, 161 pending across
subsequent packages), 411 retained, 24 remaining. These are original
diagnostic coordinates, not proven production failures or measured new
lint reduction. Final acceptance and repeated three-profile audit
remain necessary.
