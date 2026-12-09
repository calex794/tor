# RUST-NUMERIC-06B: checked Web timers, counters and measurements

Baseline: Production audit 48298878880 / artifact 16282826115.
Base main 8f07eac5a183967645e4f59e5979b89cea8a864c.
This slice classifies 39 baseline Web source-path diagnostics (including
inline tests). Twelve have prepared corrections, 24 are retained with
rationale and three overlap the Edition/resource integration #1659.

| Path under crates/web/src | Prepared | Retained | Deferred |
| --- | ---: | ---: | ---: |
| chapter_import_worker/attempt_trace.rs | 3 | 0 | 0 |
| free_pack_worker/inventory_operator.rs | 4 | 0 | 0 |
| observability.rs | 1 | 1 | 0 |
| operator_traces.rs | 0 | 11 | 0 |
| ril/sqlx_observer.rs | 1 | 5 | 0 |
| operator_overview.rs | 0 | 1 | 0 |
| flow_exposure/gate.rs | 1 | 0 | 0 |
| flow_signal_worker/providers.rs | 1 | 0 | 0 |
| auth/audience_http/render/observed/health.rs | 1 | 0 | 0 |
| flow_exposure/worker.rs | 0 | 0 | 1 |
| free_pack_worker/activation.rs | 0 | 0 | 1 |
| free_pack_worker/runner.rs | 0 | 0 | 1 |
| flow_exposure/render.rs | 0 | 2 | 0 |
| auth/audience_http/render/returns.rs | 0 | 2 | 0 |
| auth/audience_http/render/seo.rs | 0 | 2 | 0 |
| Total | 12 | 24 | 3 |

## Numeric boundaries

Reject inconsistent expected inventory counts before narrowing, summing
or advancing the cursor. Keep the four-object expected page limit and
existing error type. Check both the u64 mismatch sum and u32 total.
Earlier page producers already bound the number of receipts, so this
is defensive hardening rather than evidence of a production incident.

Preserve saturation at u64::MAX when exporting elapsed microseconds
for HTTP traces, import attempts, and SQLx observations. Explicit
checked conversions replace already bounded casts. Keep the existing
trace ID representation, including its deliberate low 64 clock bits.

Keep the recommendation exposure lease's five-second safety margin
and 25-second monotonic cap. Checked instant addition and conversion
fail closed. Keep public-page evidence unavailable if the unknown
entity count cannot be represented. For durable audience health,
check days-to-hours arithmetic once and reject invalid or empty
periods rather than inferring completeness.

## Retained coordinates

The nine operator trace float conversions, six exposure/audience/SEO
float conversions and one overview float conversion serve approximate
display, not authorization or exact storage counts. Preserve displayed
rounding and the denominator handling. Four SQLx float cast diagnostics
are the existing rounding and saturating conversion of finite
nonnegative elapsed seconds to microseconds. The one-billion-microsecond
cap and oversized-event accounting remain unchanged; do not silently
change measurement semantics. Two operator trace test casts use bounded
fixture reply lengths and one SQLx inline test uses the fixed sample
limit of eight. The trace clock's low-bit cast is intentional.

## Acceptance

Added boundary tests for zero/maximum trace duration, inventory page
limits and overflow, lease clock extremes, and invalid day periods.
No new public API, dependency, schema, trace encoding or configuration.
No new lint suppression. Required CI and Repository rules must pass;
Rust compilation and rustfmt have not been verified locally.

Cumulative Web: 57/261 baseline positions classified (18 in #1679 and
39 here); 13 source-path and 191 separate test positions remain.
Three additional source positions overlap #1659 and must be revisited
after integration. No merge or deployment. Counts are baseline
coordinates, not confirmed defects or measured lint reductions.
