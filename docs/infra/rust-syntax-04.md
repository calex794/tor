# RUST-SYNTAX-04 — method references

## Provenance and decision

Production run 48445263834, artifact 16354406272, snapshot
a00f816081cb45e0282453cc6331ab369ba54150: complete advisory,
21 members, 301 targets, cargo exit 0. Its tree is identical to
accepted main 7abf2f70fd5eccce4471480f8b882b97f4c0d014
(tree c5579cb2491f9764a92f758c1f066ebb5e60ffc8).
Inspect raw Cargo diagnostics; deduplicate by primary file, line,
column. All 79 redundant_closure_for_method_calls coordinates in
61 files have machine-applicable method-reference suggestions.
Classification after CI: 13 concise direct references in 11 paths,
34 inferred-size array-to-slice adapters retained, 31 SQLSTATE
adapters retained and one architecture-sensitive closure retained. The closure wrappers are not themselves a
heap allocation; no throughput or CPU improvement is asserted.

## Selected changes (original source coordinates)

- recommendations/src/repositories/exposure/report.rs:47:29,184:32:
  existing ExposureSurface and ObservationClass methods; identical
  optional SQL bindings, query text and access checks.
- books/src/repositories/free_inventory_cycles.rs:56:26:
  u32::checked_add; preserve checked sum, overflow rejection
  and bounded inventory page semantics.
- commerce/src/repositories/checkout/batch.rs:163:64:
  UserId::get; same optional book-owner identity, no ledger,
  ownership, transaction or SQL changes.
- books/src/services/chapter_file_import.rs:94:21:
  u8::is_ascii_digit; exact ASCII digit prefix handling.
- books/src/services/docx_import.rs:116:47:
  Node::is_element; no change to descendant order, XML/ZIP size
  bounds or external-relation/entity protections.
- storage/src/repositories/free_inventory_list_s3.rs:105:62:
  DateTime::secs; preserve optional provider timestamp and
  read-only namespace, bounds and error handling.
- web/src/author_chapter_http/new_chapter_page.rs:31:42:
  BookChapterPrice::effective_minor; preserve authorization,
  pricing default and failure handling.
- recommendations/tests/catalog_feed_pg/share_policy.rs:41:14:
  Cow::into_owned; preserve exact SQLSTATE string assertion.
- web/src/observability.rs:115:25,215:42:
  TracePublisher::counts; cfg(unix) import, same OnceLock
  initialization and counter snapshot behavior.
- web/src/ril/flow.rs:115:40:
  str::to_ascii_lowercase; retain existing URI parsing, bounded
  transient host handling and no raw referrer persistence.
- web/src/auth_startup.rs:172:39:
  Into::into for the diagnosed feature-gated startup error conversion.
  Preserve all other feature branches and fail-closed error paths.

Only methods and imports change, except collapsing a now-short iterator
chain. All 11 changed Rust paths <=600 lines (max 555). No new dependencies,
policy, SQL, schema, lint allowances or deployment. Existing tests
remain the functional contract; local cargo/rustfmt unavailable.
Require exact integration CI, repository rules and three audit profiles.

## Retained: inferred array size (34)

Prefer local inferred type to hardcoding a second copy of the
array length in a method path. These adapters pass the same borrowed
bytes to SQLx; no copy or conversion change is justified.
Paths below are relative to crates/; coordinates are those of
the original audited tree.

- accounts/src/repositories/email_ownership.rs 146:34
- accounts/src/repositories/password_reset_mail.rs 68:50
- accounts/src/repositories/postgres.rs 398:43
- accounts/src/repositories/registration_mail.rs 24:18
- accounts/src/repositories/registration_resend.rs 150:22
- discussions/src/repositories/public_book_comments.rs 546:34
- discussions/src/repositories/public_chapter_comments.rs 309:34 357:34
- mail/src/repositories/launch.rs 153:48
- mail/src/repositories/quota.rs 100:46
- mail/src/repositories/quota/ledger.rs 87:36 101:37
- mail/tests/quota_pg/mod.rs 114:38
- mail/tests/quota_pg/reset_proof.rs 23:46
- reading/src/repositories/demand.rs 115:34
- reading/src/repositories/free_open_capture.rs 175:34
- reading/src/repositories/free_s3_ref/current.rs 75:34 134:34
- reading/src/repositories/free_s3_ref/current_encrypted.rs 78:34
- reading/src/repositories/postgres.rs 113:34 181:34 226:34 339:34
- reading/src/repositories/postgres/guest_access.rs 63:34
- reading/src/repositories/postgres/guest_excerpt.rs 53:34
- reading/src/repositories/postgres/toc_window.rs 60:30 93:30 200:38
- reading/src/repositories/progress.rs 271:34 353:34
- reading/src/repositories/sync/current_free.rs 97:34 191:34
- referrals/tests/slices_pg.rs 71:21
- storage/src/repositories/admin_s3_profiles/selection.rs 246:45

## Retained: SQLSTATE error adapters (31)

Preserve the short and explicit database error extraction idiom
rather than import/qualify a trait at every call site just to remove
a warning. No changes to SQLSTATE routing, conflict/authorization
outcomes, transaction rollback, test witnesses or error ownership.

- ads/src/repositories/editorial/mod.rs 19:50
- books/src/repositories/free_key_quarantine.rs 93:43
- books/src/repositories/free_pack_jobs.rs 142:27
- books/tests/book_members_pg.rs 261:23
- books/tests/free_expected_inventory_pg/retention_race.rs 159:44
- books/tests/free_inventory_cycles_pg/pack_placement_gate.rs 119:44
- commerce/src/repositories/checkout.rs 31:19 323:27
- commerce/src/repositories/checkout/batch.rs 116:19 472:31
- commerce/src/repositories/refund_requests.rs 249:27
- commerce/tests/direct_swap_pg.rs 168:38
- commerce/tests/layers_pg/layer_picker.rs 274:23 289:23
- migrations/tests/collection_retirement_installed_upgrade_pg/contextual.rs 16:44
- migrations/tests/flow_book_indexes_pg.rs 145:23
- migrations/tests/flow_book_indexes_pg/interrupted.rs 84:23
- reading/src/repositories/audience/transaction.rs 114:67
- reading/src/repositories/flow_capture.rs 188:23
- recommendations/src/repositories/exposure/write.rs 247:19
- recommendations/src/repositories/feedback/shelf_policy.rs 83:39
- recommendations/src/repositories/report_transaction.rs 88:63
- recommendations/tests/catalog_feed_pg/share_policy.rs 40:19
- social/src/repositories/book_rooms.rs 25:43
- social/src/repositories/group_mail.rs 36:46
- social/src/repositories/mail.rs 18:43
- social/tests/slices_pg.rs 164:23
- social/tests/support/e08_book_rooms_pg.rs 94:45
- social/tests/support/e08_group_creator_lifecycle_pg.rs 90:49 109:49
- traffic_behavior/tests/ril_rollups_pg/observed.rs 384:23

## Retained: architecture-sensitive capture (1)

- traffic_behavior/src/services/recorder.rs:167:51: keep the original
  guard.observation_time() closure. Repository rules on #1718 and
  #1719 rejected the alternative because the observation-hour ordering
  test anchors this call before queue insertion and guard release.
  Restore the entire original recorder blob. Do not weaken the test
  or alter the lock/capture contract for a stylistic warning.

## Review accounting

Standalone expected Production syntax/API count 883 -> 870,
subject to fresh audit (other profiles can report additional
feature-gated coordinates). Original queue 225/892 classified
across #1713, #1714, #1717 and this tranche: 48 proposed
eliminations (9 accepted; 39 pending) and 177 retained.
This is review progress, not the current diagnostic count.
With both other pending syntax PRs, expected 844 syntax/API
coordinates, subject to combined audit. The 11 source paths
do not overlap #1714 or #1717; common evidence index must be
reconciled on integration. Next: manual_let_else (138) and
missing_const_for_fn (529). Preserve lifetime/error and
feature-gated contracts. No performance claim.

## CI correction

Initial #1719 REC acceptance 48518104884 failed on one rustfmt hunk
in observability.rs, and Repository rules 48518104873 failed the
observation-hour architecture witness described above. Apply the
exact formatter hunk and retain the original recorder source.
#1718 independently produced the same 14 source replacements:
11 of 12 Rust blobs identical, observability differs only in import
placement. Keep a single corrected candidate; no double counting.
Fresh exact-head CI remains mandatory.
