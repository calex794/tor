# RUST-MODERN-08A — residual diagnostic triage

## Accepted baseline and closure of Syntax/API

Accepted #1731 head 5d69f3f890c5e65e5f77ea1cc2f90d13eaddaa87,
tested merge 7850957c259f08634a839c8f03ef9380eedecfd5, accepted
main 79871342157e82ee25eb4c67b00472c2e005543a, identical tree
3a6e8d35b20a4a1c11ee95b06cf708e5783d5ef4. Integration CI
48561637247 25/25, compiler audit 48561637157 4/4, repository
rules 48561637254 and PERF-STATIC 48561637134 SUCCESS.
Production artifact 16412467878: COMPLETE_ADVISORY, cargo exit 0,
21 workspace members with artifacts, 301 targets, 6253 unique
warnings. Syntax/API 727 (474 missing_const_for_fn), memory/work 69,
numeric 413, resource lifetime 38, other 5006; edition 0.
Original syntax queue 892/892 classified: 168 eliminated, 724
retained, plus three subsequently eligible retained sites.
Original const queue 529/529 classified, 58 removed, 471 retained,
plus three new retained sites. This closes the original Syntax/API
review and its functional acceptance, not every warning.
Original five targeted categories: 2418 -> 1247 warnings, net
1171 fewer (48.43%). No new benchmark or runtime acceleration claim.

## Residual inventory and priorities

The review-queue.json contains only the 1247 targeted-category
records. Derive other from diagnostics.json by excluding the
codes of those records; 5006 unique diagnostics in 65 lint types.
This agrees with summary.json. Source directories (including
inline tests) account for 3533; explicit tests/examples/benches
account for 1473. Do not equate this path classification with
production runtime reachability.

| Group | Count | Review policy |
| --- | ---: | --- |
| Documentation: missing_errors_doc 1481, doc_markdown 410, too_long_first_doc_paragraph 141, missing_panics_doc 12 | 2044 | Document actual public error and panic contracts; no boilerplate |
| must_use_candidate 662, return_self_not_must_use 18 | 680 | Check API semantics and ignored results; avoid annotation quotas |
| too_many_lines | 731 | Prioritize real complexity, coupling and testability; avoid cosmetic splitting |
| redundant_pub_crate | 452 | Respect deliberate visibility and module boundaries |
| Remaining 57 lint types | 1099 | Triage correctness, resource use, test integrity, then stylistic changes |
| Total | 5006 | |

The four large groups total 3907 (78.05%). This is a lint-code
inventory, not an individual review of those 3907 sites. Keep
the existing advisory status; no blanket lint suppression.
Proceed with small correctness-sensitive groups first, then
unused work and error contracts, then inspect structural debt.
Check existing architecture tests before any structural changes.

## First individual review: 38 sites

Read deduplicated primary Cargo message spans, verify each against
the accepted source. All coordinates below refer to the accepted
snapshot before the edits.

### collection_is_never_read (2): remove

- crates/web/src/auth/layer_routes/layer_books/grid.rs:248:
  included is a Vec<String> populated for every included book,
  then never read. Remove allocation, unused conversion and push.
  Preserve visible IDs, draft addition/removal checks, marker,
  selected state, cover choices, forms, and all HTML output.
- crates/web/tests/support/e08_book_room_http.rs:28:
  remove unused vector of i64 IDs. register_with_session returns
  Result<i64, AccountWriteError>; keep all three awaited registrations
  and unwraps, session/CSRF tokens, cookies and all assertions.
  No registration, test scenario or cleanup is removed.

Production changes limited to deletion of dead collection work.
Existing regression tests remain the behavioral witnesses. No
additional test required to change an unobservable intermediate.

### suspicious_operation_groupings (7): retain

Each compares different, independently required fields. Do not
change OR to AND, swap operands or remove fences based on a
lexical similarity heuristic.

- search/src/repositories/seo_chapter_checkpoint.rs:93:
  reject no-progress sweep unless the current high-water range is complete.
- commerce/src/repositories/checkout/batch.rs:186:
  hash mismatch OR count mismatch rejects duplicate-key changed request.
- storage/src/repositories/admin_s3_profiles/selection/activation.rs:136:
  expected bucket and prior review revision independently fence activation.
- web/src/cover_delivery.rs:170:
  exact revision, SHA-256 and size all must match reserved publication.
- web/tests/chapter_import_queue_http_pg.rs:49:
  valid staging namespace, nonempty body and matching hash are required.
- web/tests/chapter_import_worker_contention_pg.rs:72: same.
- web/tests/s059_background_pg/support.rs:91: same, expected digest.

### case_sensitive_file_extension_comparisons (20): retain

The original strings are normalized before suffix matching for
user filename validation, or are case-sensitive object keys and
protocol paths. Do not broaden storage key acceptance or weaken
tests, and do not replace exact suffix semantics with Path semantics
(e.g. dotfile handling) without a separate contract review.

| Path relative to crates/ | Original lines:columns | Reason |
| --- | --- | --- |
| books/src/repositories/free_s3_publish/direct_stage.rs | 58:17 | Exact lowercase pack key |
| books/src/services/chapter_file_import.rs | 64:13,64:40 | ASCII-lowercased filename |
| books/src/services/zip_import.rs | 173:12,174:18,175:20,176:20 | Lowercased archive filename and duplicate detection |
| books/src/services/book_registration.rs | 177:12 | Lowercased DNS hostname, not a file |
| imports/src/repositories/postgres.rs | 194:18,194:45 | Lowercased filename |
| storage/src/repositories/free_expected_inventory_s3.rs | 26:70,28:13 | Exact object suffixes |
| storage/src/services/free_pack_write.rs | 68:13 | Exact pack key |
| storage/src/services/free_placement.rs | 99:12 | Exact catalog pack key |
| storage/tests/storage_gc_pg.rs | 61:17 | Exact encrypted key assertion |
| web/src/free_author_publish/pack_direct.rs | 261:17 | Exact generated key test |
| web/src/free_pack_planner.rs | 205:17 | Exact generated key test |
| web/tests/drop_04e_worker_faults/proxy.rs | 93:18 | Exact S3 path for injected faults |
| web/tests/fnd05_restored_cover_pg_s3.rs | 174:36 | Exact image route and response test |
| web/tests/cover_s3_pg.rs | 688:17 | Exact public cover URL |

### literal_string_with_formatting_args (5): retain

All five strings are literal registered route templates, not
forgotten interpolation. Substituting runtime values would break
route classification or visual fixture mapping.

- web/tests/support/e08_admin_mail_http.rs:128:27
- web/tests/support/e08_admin_mail_rooms_http.rs:245:34,246:38
- route_intelligence/src/domain/tests.rs:515:54,528:58

### needless_pass_by_ref_mut (2): retain

- observability/src/repositories/sqlite/background.rs:66:
  retain exclusive maintenance receiver; SQL DELETE mutates storage
  despite the connection API taking a shared reference. No need to
  loosen the caller's borrow contract for this lint.
- web/src/auth/auth_observation.rs:56:
  retain current receiver contract for the mutable attempt context
  and reporting side effects. No measured benefit to weakening it.

### option_option (2): retain

- web/src/operator_overview/workers.rs:19,74:
  nested Option explicitly distinguishes missing measurement,
  successful measurement with no due jobs, and a measured age.
  Flattening would conflate unknown with measured absence.

## Accounting and acceptance

Original residual queue 5006, 38 individually reviewed (0.76%),
two proposed removals and 36 intentional retentions, 4968 not yet
individually reviewed. Expected other 5004 and total 6251 if no
new diagnostics; conditional on fresh exact-head audit. Do not
count the aggregate inventory as individual closure.
Next: small potential-defect and resource/API lints including
decimal_bitwise_operands, verbose_bit_mask, manual_midpoint,
unused_async, unnecessary_wraps, unused_self, ref_option, and
stable_sort_primitive; preserve semantics and existing tests.
Two changed Rust paths, 498 production lines and 361 test lines.
No dependencies, SQL, schema, policy, permissions, lint allowances,
or deployment changes. Require full integration, repository rules,
relevant advisory workflows and all three audit profiles. Local
compiler and rustfmt unavailable.
