# RUST-MODERN-08B — small correctness and resource/API diagnostics

## Evidence

Production audit 48566032989, artifact 16414967289, tested merge
d72f3e12004d3851ab130fe7d3aa946bd78ecac3 of #1733 on main
79871342157e82ee25eb4c67b00472c2e005543a. COMPLETE_ADVISORY,
cargo exit 0, 21 members, 301 targets; 6251 unique warnings,
other 5004, syntax/API 727, numeric 413, memory/work 69,
resource lifetime 38. Both unread collection diagnostics removed,
and all four audit jobs passed. Full Integration CI still in progress
at preparation. The candidate builds on exact #1733 head
1055e288720031ccb2a9fad53ea32b6f14d181ac without replacing its files.
The nine selected lint codes have 26 unique primary coordinates
in both initial and latest Production artifacts.

## Changes (12 diagnostics)

All coordinates relative to crates/ and original source on #1733.

- recommendations/src/services/ranking.rs:228:19 (manual_midpoint):
  replace manual signed addition/division with i32::midpoint.
  Validation already restricts 0 <= low <= high < group count
  <= MAX_RANKED_BOOKS (500). This is overflow-resistant arithmetic,
  not a presently reachable overflow bug. The midpoint rounds toward
  zero, equivalent to the original for valid nonnegative bounds.
  Preserve nearest-first ordering and tie-breaking. Strengthen
  ranking_tests.rs median placement witness with the exact 0..1
  interval after the first comparison. Existing extreme signed
  position rejection and all ranking assertions remain. Supported
  by the CI compiler Rust 1.100.1; no rust-version policy change.
- web/src/recommendation_http/admin.rs:236:9 (ref_option):
  private ShareForm::shares parser takes Option<&str>, callers pass
  as_deref() on the five input fields. Same missing/invalid error,
  signed parsing, default and restore branches, validation and
  percentage values; no allocation or behavior change.
- support/tests/slices_pg.rs:331:20 and
  recommendations/src/services/surprise_schedule.rs:226:25
  (decimal_bitwise_operands): exact bit patterns 17=0x11,
  11=0x0b. Preserve the test inputs, hashes and assertions.
- stable_sort_primitive (8): replace stable sort with unstable sort
  on fully ordered primitive values or (i64,i64) pairs in tests.
  Equal items have identical values; relative order is unobservable.
  Do not remove sorting, deduplication, or assertions:
  - social/tests/slices_pg.rs:500:5
  - commerce/tests/layers_pg/layer_deleted_checkout.rs:160:5,162:5,177:5
  - commerce/tests/layers_pg.rs:294:5
  - web/tests/s049_comment_appeals_http_pg.rs:419:5
  - web/tests/s049_book_content_reports_http_pg.rs:368:5
  - web/tests/s049_book_share_reports_http_pg.rs:273:5

## Retained (14 diagnostics)

- float_cmp (2): search/src/repositories/seo_provider/parse.rs:80:56,
  109:60. Exact equality of parsed provider metric values detects
  conflicting duplicate records. An epsilon would accept a conflict
  and change validation semantics; do not introduce one.
- unused_async (5): web/src/pages/appearance.rs:5:1,48:1,62:1;
  web/src/pages/free_s3_assets.rs:5:1,19:1. Axum async handler
  signatures are part of routing integration. A sync helper plus
  wrapper is not a useful performance correction.
- unused_self (3):
  web/src/auth/notification_proof_delivery.rs:45:35: retain the
  configured delivery object's mailbox-check interface.
  web/src/yandex_cdn_purge.rs:120:21,128:27: self is used in
  cfg(test or test-cdn-loopback) endpoint overrides; production
  lint alone is not evidence that self is unnecessary.
- ref_option (1): web/src/book_follow_page.rs:187:1: keep the
  current attach boundary borrowing the optional control field;
  no observed benefit from forcing callers to change.
- unnecessary_wraps (2):
  reading/tests/paid_grant_contract.rs:33:1 and
  reading/tests/audience_pg/time/fixture.rs:76:1: fixtures intentionally
  return the Result/Option shapes used by the surrounding test
  contracts. Keep explicit distinction of allowed/denied/absent cases.
- verbose_bit_mask (1): web/src/ril.rs:114:5: SplitMix64 sampler's
  explicit low-four-bit mask matches the 1-in-16 sampling contract.
  Rewriting to trailing_zeros adds no verified benefit and is not
  needed to preserve the distribution.

## Accounting and acceptance

26 individually classified, 12 proposed removals, 14 retained.
Original other queue: 64/5006 individually reviewed, 14 proposed
removals including two independently compiler-confirmed on #1733,
50 retained, 4942 unreviewed. Both packages still require functional
acceptance. Forecast other 4992, overall 6239, subject to fresh audit.
Only two production logic/API edits; the other ten removals are test
sorts/masks. Eleven incremental Rust paths, no production file exceeds
600 lines, test files <=1000, no new dependencies, SQL, schema,
permission, policy, lint allowance, support floor or deployment.
Local cargo/rustfmt unavailable. Full integration, rules, applicable
advisory and all three compiler profiles required on the exact combined
tree. No measured runtime acceleration claim. Next: review the small
remaining correctness and API lint codes before broader structural work.
