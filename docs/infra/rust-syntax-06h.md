# RUST-SYNTAX-06H — Web const review

## Evidence and scope

Production audit 48555050665, artifact 16410995864, tested
merge 31ea2b6373708398a2aefcec0c94c0f75179af36 and accepted
main 6dce2bfaa437a56e202c95b1c94893c954c0b1bf share tree
c926ed1c03ea08f374bbab8aae0157e542bcc2c8. Integration 25/25,
four workflows successful. Production syntax/API 732,
missing_const_for_fn 479, numeric 413, memory/work 69,
resource lifetime 38, other 5006, cargo exit 0.
The combined 06F/G checkpoint removed fourteen expected
diagnostics. PRs #1729, #1730 and evidence-only #1716 are
merged. The earlier HTTP comparison remains an isolated
historical experiment, not evidence for this const tranche.

Read raw cargo.jsonl and deduplicate primary coordinates for
all 112 Web missing_const_for_fn diagnostics. The selected
seven coordinates have exact source matches in accepted main.
Classify the remaining 105 by reported function signature
and intended API role; const is not required merely because
the compiler could accept it.

## Selected conversions (7)

Paths relative to crates/web/.

| Path | Original lines | Count | Contract |
| --- | ---: | ---: | --- |
| src/auth/audience_http/render/groups.rs | 69 | 1 | Fixed group filter keys |
| src/auth/book_appeal_markup.rs | 32,40 | 2 | Fixed author and admin appeal route segments, not authorization |
| src/flow_exposure/render/attention.rs | 18 | 1 | Stable machine-readable attention quality keys |
| src/flow_exposure/render/reading.rs | 39 | 1 | Stable reading-diagnostic state keys |
| src/g09_operator.rs | 55 | 1 | Exact reconciliation route slugs |
| src/pages/site_theme.rs | 19 | 1 | Fixed HTML theme attribute contract |

Only const qualifiers change in production. Six new tests
exercise actual const initializers, assert every variant's
exact existing representation, and preserve the group key
and route parser contracts. Existing tests remain intact.
No authorization, HTTP status, access policy, worker state,
analytics thresholds, storage operation, SEO or CSS changes.

## Intentional retention (105)

### Runtime error and response decisions (45)

Keep HTTP status, retry/deny and worker-error mappings runtime: their branches express evolving failure and security policy, not a compile-time interface.

| Path | Original lines | Count |
| --- | ---: | ---: |
| src/auth/admin_creator_payouts.rs | 57 | 1 |
| src/auth/admin_creator_payouts/posting.rs | 37 | 1 |
| src/auth/admin_mail_cost/activation.rs | 85 | 1 |
| src/auth/admin_mail_cost/mod.rs | 133 | 1 |
| src/auth/admin_mail_cost/profile.rs | 35 | 1 |
| src/auth/admin_refund_review/approval.rs | 67 | 1 |
| src/auth/admin_refund_review/rejection.rs | 69 | 1 |
| src/auth/book_follow_actions.rs | 18 | 1 |
| src/auth/book_ownership_finance.rs | 144,153,164 | 3 |
| src/auth/book_shares.rs | 161 | 1 |
| src/auth/book_stars.rs | 25 | 1 |
| src/auth/checkout.rs | 45 | 1 |
| src/auth/collections.rs | 129 | 1 |
| src/auth/complete_chapter.rs | 26 | 1 |
| src/auth/creator_finance.rs | 263 | 1 |
| src/auth/creator_follows.rs | 112 | 1 |
| src/auth/direct_swap_browser.rs | 78 | 1 |
| src/auth/layer_checkout_api.rs | 45 | 1 |
| src/auth/layer_routes/layer_books.rs | 110 | 1 |
| src/auth/library_actions.rs | 35 | 1 |
| src/auth/mail.rs | 46 | 1 |
| src/auth/moderation_books.rs | 82 | 1 |
| src/auth/moderation_covers.rs | 58 | 1 |
| src/auth/moderation_registration.rs | 47 | 1 |
| src/auth/rankings.rs | 67 | 1 |
| src/auth/referral_alias.rs | 19 | 1 |
| src/auth/support_bundle/../support.rs | 31 | 1 |
| src/auth/sync_actions.rs | 66 | 1 |
| src/auth/text_issues.rs | 43 | 1 |
| src/editorial_http/mod.rs | 75 | 1 |
| src/free_author_publish.rs | 159 | 1 |
| src/free_pack_planner.rs | 128 | 1 |
| src/free_pack_worker/runner.rs | 36,45 | 2 |
| src/free_reader_http/encrypted_single.rs | 205 | 1 |
| src/free_reader_http/encrypted_source.rs | 24 | 1 |
| src/free_reader_http/layer_archive/asset.rs | 36 | 1 |
| src/free_reader_http/layer_archive/encrypted.rs | 27 | 1 |
| src/homepage_updates.rs | 73 | 1 |
| src/lib.rs | 211 | 1 |
| src/paid_grants_http.rs | 180 | 1 |
| src/paid_grants_http/text_issues.rs | 36 | 1 |
| src/recommendation_http/admin.rs | 266 | 1 |

### Presentation and diagnostic wording (16)

Keep human-readable explanatory copy, status text and response markup runtime; these are presentation and policy surfaces, not machine identifiers.

| Path | Original lines | Count |
| --- | ---: | ---: |
| src/auth/audience_http/render/evidence.rs | 88 | 1 |
| src/auth/audience_http/render/funnel.rs | 203,211 | 2 |
| src/auth/audience_http/render/visits.rs | 117,125 | 2 |
| src/auth/audience_http/signals/render.rs | 174,191,199 | 3 |
| src/editorial_http/render.rs | 9 | 1 |
| src/flow_exposure/render.rs | 107 | 1 |
| src/flow_exposure/render/attention.rs | 25 | 1 |
| src/flow_exposure/render/reading.rs | 46 | 1 |
| src/operator_overview.rs | 106 | 1 |
| src/operator_overview/workers.rs | 98 | 1 |
| src/pages/library.rs | 86 | 1 |
| src/pages/seo_head.rs | 14 | 1 |

### Runtime state, validation, resources and feature policy (38)

Keep live request and delivery evidence, configured cookies and endpoints, validation, worker and service construction, feature switches, runtime sampling and health checks ordinary functions.

| Path | Original lines | Count |
| --- | ---: | ---: |
| examples/drop_inventory_audit.rs | 73 | 1 |
| src/auth/audience_http/render/evidence.rs | 24 | 1 |
| src/auth/book_origin_metadata/chapter_order.rs | 82 | 1 |
| src/auth/checkout_browser.rs | 42 | 1 |
| src/auth/continuation_stats.rs | 23 | 1 |
| src/auth/mail_book_previews.rs | 46 | 1 |
| src/auth/reset_queue/dispatch.rs | 105 | 1 |
| src/auth/support_bundle/../support_identity.rs | 8 | 1 |
| src/auth_cookies.rs | 23,31,57 | 3 |
| src/book_follow_page.rs | 32,39 | 2 |
| src/chapter_import_worker/attempt_trace.rs | 49 | 1 |
| src/cover_private_gc_ops.rs | 30 | 1 |
| src/cover_worker.rs | 25 | 1 |
| src/flow_signal_worker/evidence.rs | 105 | 1 |
| src/free_pack_gateway.rs | 101,108 | 2 |
| src/free_reader_http.rs | 66 | 1 |
| src/guest_reading_pilot.rs | 58 | 1 |
| src/moderation_overdue_worker.rs | 29 | 1 |
| src/paid_author_bootstrap.rs | 24 | 1 |
| src/paid_author_publish.rs | 65 | 1 |
| src/recommendation_http/visits.rs | 16,41 | 2 |
| src/recommendation_worker/returns.rs | 2,6 | 2 |
| src/ril.rs | 110 | 1 |
| src/runtime_diagnostics/worker_runtime.rs | 112 | 1 |
| src/seo_http/chapter_delivery.rs | 37,41,45,49 | 4 |
| src/seo_http/chapter_page.rs | 40 | 1 |
| src/worker_health.rs | 72 | 1 |
| src/yandex_cdn_purge.rs | 120,128 | 2 |

### Integration fixtures (6)

Leave runtime test data, environment flags, metrics and storage operation intents ordinary functions.

| Path | Original lines | Count |
| --- | ---: | ---: |
| tests/audience_sources_http_pg.rs | 110 | 1 |
| tests/drop_04d_worker_pg_minio/catalog_provider.rs | 30 | 1 |
| tests/exposure_http_pg.rs | 125 | 1 |
| tests/flow_funnel_http_pg.rs | 157 | 1 |
| tests/free_author_s3_pg/admin_s3/selection.rs | 45 | 1 |
| tests/free_author_s3_pg/admin_s3/selection/activation.rs | 78 | 1 |

## Accounting and final acceptance

All 112 original Web const candidates classified; seven
proposed removals and 105 deliberate retentions. Original
const queue: 529/529 reviewed, 60 proposed removals (53
accepted, seven pending), 469 retained. Original overall
Syntax/API queue: 892/892 reviewed, 170 proposed removals
(163 accepted, seven pending), 722 retained. Three newly
eligible policy/state functions from earlier tranches are
tracked separately, all retained: Commerce entitlement
decision, Support administrator authorization, and Traffic
record_flow mutable aggregation. Reconcile the final raw
diagnostic signatures against the original and preceding
artifacts, including newly surfaced candidates.

Actual accepted Production baseline 732 syntax/API, 479 const.
Expected final 725/472 if no newly eligible functions appear:
722 original retained plus three new; const 469 original
retained plus three new. These are forecasts until exact-head
compiler evidence and full integration pass. All 892 original
coordinates have an explicit decision, not 892 code changes.
No new lint allowances or relaxed gates. Require full integration,
rules, relevant feature-specific checks and all three audit
profiles. Review the exact merge tree before acceptance, and
verify the post-merge audit against accepted main. Local
rustfmt and compiler unavailable. No deployment, dependency
or schema changes, nor runtime performance claim. The 5006
other diagnostics are outside this Syntax/API queue.
