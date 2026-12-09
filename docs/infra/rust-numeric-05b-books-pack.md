# RUST-NUMERIC-05B / DROP-05a-c, DROP-R4a-c, G-09, S062

Baseline: Production audit 48298878880 / artifact 16282826115.
Base main 8f07eac5a183967645e4f59e5979b89cea8a864c.
This slice addresses 36 original Books numeric diagnostics:

| Path under crates/books/src/repositories | Original positions |
| --- | ---: |
| free_pack_activation.rs | 1 |
| free_pack_attach.rs | 8 |
| free_pack_cutover.rs | 9 |
| free_pack_jobs.rs | 4 |
| free_pack_planner.rs | 2 |
| free_pack_reader.rs | 2 |
| free_pack_rollback.rs | 10 |
| Total | 36 |

## Behavior and invariants

Check stored signed chapter counts rather than casting them to usize.
Check unsigned PACK sizes, manifest sizes, seek-table starts, frame
sizes and frame offsets before they enter PostgreSQL bigint bindings.
Cutover and rollback reject nonrepresentable target sizes with
Conflict before opening a database transaction; candidate attachment
retains Invalid for malformed receipts. Reuse checked local values
for subsequent exact metadata comparisons. Planner and reader keep
their existing admission limits.

Do not change SQL, lock order, generations, fingerprint bytes,
SINGLE/PACK layout, existing geometry and size limits, independent
proof requirements, source membership, authorization, lease epochs,
or the idempotent replay semantics. No automatic SINGLE fallback,
deletion, shared API change, new dependency or migration.

Most replaced casts were already protected by validated bounds and
authoritative fingerprint checks. They are defensive hardening,
not evidence of 36 actual bugs.

## Regression controls

Extended the existing disposable PostgreSQL atomic activation
scenario: forge each target or frame size/offset field with u64::MAX,
require rejection by attachment, activation and rollback, verify
no active member pointer was committed, then retain the competing
valid activation and replay tests. These controls demonstrate
fail-closed public repository behavior; fingerprint checks may
reject malformed frames before reaching a checked SQL binding.
The test file remains under the existing 1000-line cap.

## Acceptance and outstanding scope

Required Repository rules and Integration CI, including real
PostgreSQL and storage regression. Rust compilation, formatting,
and new test outcomes are not yet verified. No lint suppression.
Report measured warning reductions only after an integrated audit.

Cumulative Books: 64 of 207 baseline diagnostics addressed
(28 in #1669 plus 36 here). Remaining source positions: 20 direct
finalization, nine direct stage (overlaps #1659), five inventory and
quarantine. The 109 separate test positions still need triage.
No merge or deployment in this slice.
