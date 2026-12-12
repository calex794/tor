# RUST-MODERN-08C — returned-value contracts and small residual lints

## Evidence

#1733 accepted after Integration 25/25, compiler audit 4/4,
repository rules and PERF-STATIC SUCCESS. Main
62f15aac33dee978f5ab4484ea17ea0858914adf has exact tested tree
19f30e07028c0568f4c25b15532c4a55aa338e27.
#1734 exact head b9d6a27370a20c45546d57538aaba933707a8f2c,
tested merge 23cabbc0586041388bae4fb058f4c572e43d06e1,
Production audit 48567851543 artifact 16414109894 confirms
6239 unique warnings, other 4992, syntax/API 727, numeric 413,
memory/work 69, resource lifetime 38. Both earlier residual
packages' 14 proposed removals are now compiler-confirmed;
12 remain pending functional acceptance in #1734.
This candidate preserves #1734 and accepted main as parents.

Review 60 primary coordinates in 17 additional lint types from
the complete Production artifact 16414967289, reading raw
Cargo spans. Cross-reference 15 overlapping must_use_candidate
diagnostics at the identical function locations. Therefore 75
additional unique diagnostics classified, not 75 different
functions. Verify every changed source blob against #1734.
No mechanical repository-wide replacement.

## Returned-value contracts (33 diagnostic removals proposed)

All 18 return_self_not_must_use methods return a new configured
value. Add #[must_use] to the function, not the entire type.
This is particularly valuable for the borrowing search builder:
discarding its result would keep the previous viewer context.
Consuming builders similarly must not silently discard settings.
No changes to their bodies, default behavior, permissions, feature
gates, resource use or runtime API. The new warning contract
is intentional; require full compiler evidence and check for
previously ignored results instead of suppressing new warnings.

| Path relative to crates/ | Original lines | Count |
| --- | --- | ---: |
| reading/src/repositories/progress.rs | 24,29,34 | 3 |
| reading/src/repositories/library.rs | 27 | 1 |
| reading/src/repositories/sync.rs | 28,33,38 | 3 |
| reading/src/repositories/book_follows.rs | 26 | 1 |
| search/src/repositories/mod.rs | 40 | 1 |
| commerce/src/repositories/checkout.rs | 52,63 | 2 |
| traffic_behavior/src/domain/paths.rs | 78 | 1 |
| traffic_behavior/src/domain/mod.rs | 214 | 1 |
| web/src/chapter_import_worker.rs | 53 | 1 |
| web/src/cover_delivery.rs | 38 | 1 |
| web/src/free_author_publish/pack_direct.rs | 26,32 | 2 |
| web/src/paid_author_publish.rs | 65 | 1 |

All except the two pack_direct methods and paid_author_publish
also have must_use_candidate at the same original coordinate.
Count those 15 individually, and do not count them again during
the subsequent broader must_use_candidate review. Previously
classified missing_const_for_fn retentions are unchanged.

## Other selected changes (12 diagnostic removals proposed)

| Lint | Path relative to crates/ | Original line | Preserved contract |
| --- | --- | --- | --- |
| bool_to_int_with_if | accounts/src/repositories/auth_spray.rs | 97 | i32::from; SQL bind type and exact distinct-target increment |
| bool_to_int_with_if | storage/src/repositories/reconciliation_reverse.rs | 260 | i64::from; reference count only on inserted row |
| bool_to_int_with_if | commerce/tests/slices_pg/d06_multi_wallet_contention.rs | 142 | Exact reservation count assertion |
| bool_to_int_with_if | reading/tests/audience_pg/intent.rs | 136,137 | Same period-specific counts |
| ignore_without_reason | ads/tests/editorial_pg.rs | 683 | Same ignore status, describe verified disposable tor_ci fixture requirement |
| bool_assert_comparison | storage/tests/storage_registry_pg.rs | 186 | Assert the same successful restart verification with original message |
| bool_assert_comparison | storage/tests/storage_reconciliation_pg.rs | 432 | Assert the same successful cycle start |
| string_lit_as_bytes | storage/src/services/crypto/tests.rs | 164 | Identical ASCII bytes |
| single_char_pattern | discussions/tests/public_book_comments_pg.rs | 414 | Same exact UTC suffix |
| single_char_pattern | web/src/recommendation_http/admin/contextual/render.rs | 58 | Same hyphen replacement and escaping |
| single_char_pattern | web/tests/ril_cost_map_contract.rs | 61 | Same forbidden query delimiter assertion |

## Intentional retention (30 diagnostics)

13 duration_suboptimal_units sites: the time quantities are exact
and several test boundary witnesses deliberately use milliseconds.
Do not require newer Duration constructors solely for style while
the separate Rust support-floor decision #1700 remains open.

- accounts/src/repositories/recipient_dns/mod.rs:57
- storage/src/repositories/reconciliation.rs:13
- traffic_behavior/src/services/recorder.rs:71
- storage/tests/storage_reconciliation_pg.rs:53
- web/src/flow_exposure/worker.rs:286
- web/src/g09_bootstrap/schedule.rs:17
- traffic_behavior/src/services/recorder/flow_health.rs:183,195,231,237,244,250,256

Other retentions, using original primary source coordinates:

- comparison_chain (3): web/src/auth/direct_swap_browser.rs:204,251;
  web/tests/cover_s3_pg/cdn_fake.rs:28. Preserve explicit money-sign
  branches and provider-state fixture order; a match is stylistic.
- default_trait_access (3): recommendations/tests/book_stars_pg.rs:264;
  web/src/flow_exposure/render/attention.rs:295;
  web/tests/flow_signals_http_pg.rs:350. Inferred default types are clear.
- unnecessary_trailing_comma (3): web/src/auth/continuation_stats.rs:159;
  web/tests/paid_grants_s3_pg/layer_fixtures.rs:54;
  web/tests/support/e08_group_mail_http.rs:470. No behavioral benefit.
- inconsistent_struct_constructor (2):
  accounts/src/repositories/moderation_books.rs:122;
  web/src/flow_exposure/mod.rs:123. Named field construction is explicit.
- empty_enums (1): web/src/auth/audience_http/public_pages.rs:14.
  Diagnostic anchored in derived Deserialize for empty Selection struct
  with deny_unknown_fields; preserve rejection of unexpected query fields.
- explicit_iter_loop (1): web/src/auth/library_page.rs:230.
  Explicit header value iteration makes the multi-cookie contract clear.
- manual_assert (1): storage/tests/drop_yandex_provider.rs:272.
  Preserve exact failure marker in provider probe.
- match_wild_err_arm (1):
  web/tests/drop_04d_worker_pg_minio/catalog_provider.rs:38.
  Fail closed on any invalid environment opt-in other than missing.
- range_plus_one (1): contracts/src/reader_text.rs:222.
  Keep explicit exclusive byte offset for inline code, including empty
  contents and UTF-8 boundaries. No new slicing contract.
- trivially_copy_pass_by_ref (1):
  recommendations/src/services/reader_end_shelf/policy.rs:156.
  Test tally forwards the same borrowed policy to select_shelf_with_policy;
  no measured benefit from changing this fixture interface.

## Accounting and acceptance

75 additional diagnostic coordinates classified, including 15
overlapping must_use_candidate sites. 45 removals proposed and
30 intentional retentions, in 23 additional Rust paths. Original
other queue 139/5006 reviewed: 59 proposed removals (14 compiler
confirmed, two accepted in main), 80 retained, 4867 unreviewed.
Forecast other 4947 and total 6194 if no newly exposed diagnostics.
Do not treat this forecast as measured. No changed assertions are
weaker; no new tests for attribute-only warning contracts. No SQL,
schema, dependency, access policy, lint suppression, release or
deployment changes. Production files <=600, tests <=1000.
Local compiler/rustfmt unavailable. Require exact full CI and all
three advisory profiles; inspect new unused_must_use warnings if any.
Next: remaining small groups and must_use candidates, then structural
complexity and actual public error documentation.
