# RUST-MODERN-04C: significant-drop review

Issue #1655. Evidence: Production audit 48302614530, job 148298613531,
artifact 16284207100, checked merge snapshot 6a6c32f673dc693ca0365733d34742a57c79ede8.
Coordinates below refer to that snapshot, not to the evolving main branch.
All-features reports the same 40 occurrences by count; compare coordinates again
at integrated acceptance. Default reports 35.

## Review result

40 reported occurrences reviewed: 2 actionable test-store sites, 38 retained
with explicit reasons. This is a review result, not a clean lint count.
No blanket allow/expect attributes, no production behavior changes.
A diagnostic can be mechanically removable yet not a resource problem.

Codes:
- T: terminal release or already appropriately scoped; no meaningful
  post-use work that justifies changing drop order.
- P: protected operation; the borrowed value or protocol invariant requires
  retaining the guard through its full use.
- M: ownership moved to consuming operation; adding drop after the move
  cannot compile and is not an earlier release opportunity.
- F: change proposed; copy the size-bounded test snapshot while guarded,
  release the guard, then hash the owned bytes.

| Source path (under crates/) | Audit line(s) | Decision | Reason |
| --- | --- | --- | --- |
| accounts/src/services/recipient_dns_cache/mod.rs | 98 | T | Slot insertion is atomic; only Some(state) follows. |
| accounts/src/services/recipient_dns_cache/tests.rs | 153 | T | Last two assertions then scope exit. |
| mail/src/services/launch/mod.rs | 91 | T | Publish review then return challenge; preserve fail-closed ordering. |
| mail/src/services/launch/mod.rs | 129 | P | Review borrow remains live through freshness, scope and evidence checks. |
| mail/src/services/launch/mod.rs | 159 | T | Confirming state published immediately before return. |
| mail/src/services/launch/mod.rs | 197 | T | Armed state published immediately before return. |
| mail/src/services/launch/mod.rs | 234 | T | Protected checks and stop transition end at return. |
| mail/src/services/launch/mod.rs | 292 | T | Keep approval consumption and state transition ordering. |
| mail/src/services/launch/mod.rs | 313, 322 | T | Stop transition is followed only by return (2). |
| mail/src/services/launch/operator_test.rs | 24 | T | Publish one-shot Testing state then return grant. |
| mail/src/services/launch/operator_test.rs | 60, 78 | P | Keep borrow checks and single-use stop/freshness order (2). |
| observability/src/services/mod.rs | 42 | P | Record borrows mutex contents through all histogram updates. |
| search/tests/public_pages_pg/head.rs | 93 | T | Existing explicit scope ends before next async call. |
| storage/src/repositories/admin_s3_profiles/selection/activation/reconcile.rs | 62 | P | Serialize slot/receipt reconciliation through read-only PG commit; do not unlock on only one branch. |
| storage/src/services/free_chapter.rs | 178 | T | cfg(test) fake immutable write then return. |
| storage/tests/paid_author_source_pg.rs | 50 | T | Fake immutable write then return. |
| storage/tests/storage_paid_asset_pg.rs | 42 | T | Fake immutable insertion then return. |
| storage/tests/storage_registry_pg.rs | 36, 49 | T | Borrow through mutation; terminal fake write (2). |
| web/src/auth/reset_delivery.rs | 126 | M | Permit consumed by send; release is controlled by the callee. |
| web/src/cover_worker.rs | 92 | P | Metrics borrow remains live through all counter updates. |
| web/tests/chapter_import_queue_http_pg.rs | 52 | T | Fake store insertion then return. |
| web/tests/chapter_import_queue_http_pg.rs | 71 | F | Hash the owned snapshot after releasing the mutex. |
| web/tests/chapter_import_worker_contention_pg.rs | 75 | T | Fake store insertion then return. |
| web/tests/chapter_import_worker_contention_pg.rs | 94 | F | Hash the owned snapshot after releasing the mutex. |
| web/tests/chapter_import_worker_contention_pg.rs | 123 | T | Bounded copy followed immediately by return. |
| web/tests/exposure_http_pg.rs | 261, 353, 464, 587 | M | cleanup(self) consumes fixture; epoch lock intentionally spans cleanup (4). |
| web/tests/exposure_http_pg/health.rs | 18, 81, 179, 295, 319, 364, 399, 452 | M | cleanup(self) consumes fixture; do not drop after move (8). |

Totals: T=19, P=6, M=13, F=2.

## Change and acceptance

Only the two fake import stores' read verification changes: missing keys
still return Unavailable, invalid size or hash still returns Corrupt,
and a valid snapshot is cloned exactly once. Check sizes before allocation;
hash only the owned bounded snapshot. A size-valid corrupt snapshot now
requires a bounded copy before hash rejection, whereas previously it did
not. Do not extrapolate these test changes to production throughput.

Rerun the affected import/worker contention PostgreSQL regressions, normal
repository rules, and the integrated three-profile compiler audit after
the edition candidate and resource drafts are reconciled. Recheck all
40 coordinates and remaining warnings, including production-critical
lock invariants. Preserve audit warnings for reviewed nonissues rather
than hiding them to improve counts. Do not merge this diagnostic draft
or deploy without separate acceptance.
