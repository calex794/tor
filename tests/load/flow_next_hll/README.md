# FLOW-NEXT HLL-01/02 — authority inventory and synthetic cardinality

F-12/S046, stacked on #1919 at f09cf45f. Base main 842ce56b. This is a test-only package. The candidate contract is [here](../../../docs/contracts/flow-next-audience-identity-v1.md). No runtime, DDL, dependency, key, guest ID, collection, production or VPS change. The older proof path remains anonymous.

## HLL-01: concrete source inventory (read-only audit)

| Existing source on main | Evidence / boundary |
| --- | --- |
| [A authority](../../../crates/accounts/src/repositories/authority.rs) | Session digest -> active, unexpired, nonrevoked account; session_actor bounded by server and caller deadlines. Reuse typed UserId, not client claims or raw auth cookies. |
| [H/I ingest](../../../crates/web/src/flow_exposure/ingest.rs) | Same-origin and marker, event validation, registered proof, editorial guard, existing session token -> active_session_user; actor passed to record_in_epoch. No guest identifier is created. |
| [F write](../../../crates/recommendations/src/repositories/exposure/write.rs) | Actor is ephemeral ACL/Hide authorization input. Digest/book/surface/campaign/slot/clock persisted, not actor. Preserve current path and its negative tests; do not assume actor at issue and callback are the same. |
| [C audience](../../../crates/reading/src/repositories/audience.rs) | Existing COUNT(DISTINCT e.user_id), unique readers/starts/completions. Exact reference for retained qualifying accounts, not visitors or repeat activity. |
| [C closed](../../../crates/reading/src/repositories/audience/closed.sql) | Trusted canonical C/outbox correlation, first completion by account/book, explicit unmatched proof-hours. Preserve time and coverage semantics. |
| [F PG tests](../../../crates/recommendations/tests/exposure_pg.rs) | Explicit identity-column absence in existing proof/hourly tables, real replay and rights. Keep these tests unchanged. |
| [Legacy retirement](../../../docs/contracts/flow-collection-retirement-db-v1.md) | Retired writers fenced with SQLSTATE 55000; canonical C, preferences and commerce preserved. Do not revive old APIs, scopes or tables. |

Account-only synthetic HLL can proceed without a new account/identity owner. Production HLL-01 signoff remains open: identify actual issuance owner and private binding transaction, define callback actor changes, scope and erasure, review legal bases, guest storage and disclosure. No production authorization inferred from existing session or C facts.

## HLL-02: isolated Rust candidate

`cargo test -p tor-recommendations --test flow_next_hll -- --nocapture`. The current Integration and REC workflows already run all targets; no workflow relaxation or added dependency. Four Rust tests cover empty/exact sparse/promotion/rank boundaries, overlapping mixed sparse+dense union/replay/order/incompatible epochs and namespace, truncated/oversized/noncanonical codec, and 384 precision/cardinality/seed combinations against an independent original-ID HashSet with repeated visits. The 64-bit SplitMix permutation is synthetic only; no production cryptography claim.

One versioned 8-byte header plus sorted 64-bit hash payload or packed 6-bit registers. p12/p14 candidates:

| p | Max sparse distinct hashes | Dense payload | Encoded total | Dense in-memory register payload |
| --- | ---: | ---: | ---: | ---: |
| 12 | 384 | 3072 B | 3080 B | 4096 B |
| 14 | 1536 | 12288 B | 12296 B | 16384 B |

Sparse BTreeSet heap overhead not measured. Bounded decode rejects unsupported precision, namespace, epoch=0, representation, impossible ranks, noncanonical sorted hashes, unexpected lengths. Scope/day and identity authorization outside this model; exact sparse hashes are not anonymous. No subtraction. This is classical HLL with linear counting (not HLL++). Header is not an authenticated or production format. A well-formed but modified payload is not detected by this codec; storage integrity/authentication remains HLL-03/04.

## Executed independent Python reference

`python3 tests/load/flow_next_hll/reference.py`: 32 seeds × 6 cardinalities × 2 precisions = 384 comparisons; Python random 64-bit streams, distinct reference set, classical HLL and linear counting, independently of Rust implementation and SplitMix. Local execution observed:

| Distinct | p12 RMSE | p12 worst abs | p14 RMSE | p14 worst abs |
| ---: | ---: | ---: | ---: | ---: |
| 64 | 0.000% | 0.000% | 0.000% | 0.000% |
| 512 | 1.371% | 3.039% | 0.000% | 0.000% |
| 2000 | 1.103% | 2.841% | 0.504% | 0.946% |
| 10000 | 2.839% | 4.397% | 0.601% | 1.190% |
| 50000 | 1.821% | 5.764% | 1.313% | 3.351% |
| 100000 | 1.819% | 5.715% | 0.790% | 1.922% |

Not a Rust execution or a guaranteed error bound. Bias near the classical small-range correction transition is visible (p12 at 10k, p14 at 50k). Do not choose precision on asymptotic RSE alone; compare HLL++/improved estimators and skew/multi-scope loads before production. No local Rust compiler, rustfmt or PG execution available. Exact-head CI mandatory. HLL-03 PG grouped merge, physical size/WAL, checkpoint and retention are separate next gates.
