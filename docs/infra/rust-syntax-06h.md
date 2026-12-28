# RUST-SYNTAX-06H — Web const review and queue closure

## Evidence

Accepted consolidated #1729 Integration CI 25/25, compiler audit
4/4, repository rules and PERF-STATIC SUCCESS. Tested merge
31ea2b6373708398a2aefcec0c94c0f75179af36, accepted main
6dce2bfaa437a56e202c95b1c94893c954c0b1bf, both tree
c926ed1c03ea08f374bbab8aae0157e542bcc2c8.
Production run 48555050665 artifact 16410995864: syntax/API 732,
missing_const_for_fn 479, numeric 413, memory/work 69,
resource lifetime 38, total 6258 unique diagnostics.
#1730 and #1716 included by ancestry; historical HTTP results
are not evidence of runtime acceleration from const changes.

Compare all original Web primary spans in artifact 16354406272
against fresh artifact 16410995864. Deduplicate by path, line and
column, normalize relative paths and compare multisets of path
and signature text. Original 112, current 112; zero added or
removed signatures. Current coordinates below follow the fresh
audit, relative to crates/web/. Inspect raw function spans and
selected exact source blobs. Keep policy, live state and error
handling ordinary functions even when const is technically possible.

## Selected conversions (5)

| Path | Current line:column | Contract |
| --- | --- | --- |
| src/auth/audience_http/render/groups.rs | 69:1 | Stable group filter keys |
| src/flow_exposure/render/attention.rs | 18:5 | Stable diagnostic quality keys |
| src/flow_exposure/render/reading.rs | 39:5 | Stable reading evidence state keys |
| src/g09_operator.rs | 55:1 | Fixed read-only inventory direction slugs |
| src/pages/site_theme.rs | 19:5 | Fixed allowlisted HTML theme attributes |

Only const qualifiers change in production. Five new unit tests
use actual const initializers and assert all exact mappings.
No change to report calculations, unknown-evidence handling,
routing/access, inventory actions, cookie parsing, HTML injection
boundaries, CSP or response caching. Max changed Rust file 416 lines.

## Retained (107)

### Runtime fixtures and operator examples (7)

These are live fixtures or report extraction helpers; no need to
introduce compile-time contracts.

- examples/drop_inventory_audit.rs 73:5
- tests/audience_sources_http_pg.rs 110:1
- tests/drop_04d_worker_pg_minio/catalog_provider.rs 30:1
- tests/exposure_http_pg.rs 125:5
- tests/flow_funnel_http_pg.rs 157:1
- tests/free_author_s3_pg/admin_s3/selection.rs 45:1
- tests/free_author_s3_pg/admin_s3/selection/activation.rs 78:1

### HTTP error, validation and retry policy (46)

Preserve runtime error classification and policy evolution,
including deliberate indistinguishability of missing entitlements
and ciphertext, exact HTTP responses, and retryable versus terminal
worker outcomes. No new const API promise for these decisions.

- src/auth/admin_creator_payouts.rs 57:1
- src/auth/admin_creator_payouts/posting.rs 37:1
- src/auth/admin_mail_cost/activation.rs 85:1
- src/auth/admin_mail_cost/mod.rs 133:1
- src/auth/admin_mail_cost/profile.rs 35:1
- src/auth/admin_refund_review/approval.rs 67:1
- src/auth/admin_refund_review/rejection.rs 69:1
- src/auth/book_follow_actions.rs 18:1
- src/auth/book_ownership_finance.rs 144:1, 153:1, 164:1
- src/auth/book_shares.rs 161:1
- src/auth/book_stars.rs 25:1
- src/auth/checkout.rs 45:1
- src/auth/collections.rs 129:1
- src/auth/complete_chapter.rs 26:1
- src/auth/continuation_stats.rs 23:5
- src/auth/creator_finance.rs 263:1
- src/auth/creator_follows.rs 112:1
- src/auth/direct_swap_browser.rs 78:1
- src/auth/layer_checkout_api.rs 45:1
- src/auth/layer_routes/layer_books.rs 110:1
- src/auth/library_actions.rs 35:1
- src/auth/mail.rs 46:1
- src/auth/moderation_books.rs 82:1
- src/auth/moderation_covers.rs 58:1
- src/auth/moderation_registration.rs 47:1
- src/auth/rankings.rs 67:1
- src/auth/referral_alias.rs 19:1
- src/auth/support.rs 31:1
- src/auth/sync_actions.rs 66:1
- src/auth/text_issues.rs 43:1
- src/editorial_http/mod.rs 75:1
- src/free_author_publish.rs 159:1
- src/free_pack_planner.rs 128:1
- src/free_pack_worker/runner.rs 36:5, 45:5
- src/free_reader_http/encrypted_single.rs 205:1
- src/free_reader_http/encrypted_source.rs 24:1
- src/free_reader_http/layer_archive/asset.rs 36:1
- src/free_reader_http/layer_archive/encrypted.rs 27:1
- src/homepage_updates.rs 73:1
- src/lib.rs 211:1
- src/paid_grants_http.rs 180:1
- src/paid_grants_http/text_issues.rs 36:1
- src/recommendation_http/admin.rs 266:1

### Presentation and evidence policy (17)

Human-facing diagnostic text, mutable labels and reporting evidence
should not acquire const commitments merely to reduce a lint count.

- src/auth/audience_http/render/evidence.rs 24:1, 88:1
- src/auth/audience_http/render/funnel.rs 203:1, 211:1
- src/auth/audience_http/render/visits.rs 117:1, 125:1
- src/auth/audience_http/signals/render.rs 174:1, 191:1, 199:1
- src/editorial_http/render.rs 9:1
- src/flow_exposure/render.rs 107:1
- src/flow_exposure/render/attention.rs 25:5
- src/flow_exposure/render/reading.rs 46:5
- src/operator_overview.rs 106:1
- src/operator_overview/workers.rs 98:1
- src/pages/library.rs 86:1
- src/pages/seo_head.rs 14:1

### Runtime configuration, security, validation and evidence (37)

Keep route selection, security cookie policy, feature flags, resource
construction, runtime proof/accessors, monitoring, sampling and
provider configuration ordinary functions. No policy change.

- src/auth/book_appeal_markup.rs 32:5, 40:5
- src/auth/book_origin_metadata/chapter_order.rs 82:5
- src/auth/checkout_browser.rs 42:1
- src/auth/mail_book_previews.rs 46:1
- src/auth/reset_queue/dispatch.rs 105:1
- src/auth/support_identity.rs 8:1
- src/auth_cookies.rs 23:5, 31:5, 57:5
- src/book_follow_page.rs 32:5, 39:5
- src/chapter_import_worker/attempt_trace.rs 49:5
- src/cover_private_gc_ops.rs 30:1
- src/cover_worker.rs 25:5
- src/flow_signal_worker/evidence.rs 105:1
- src/free_pack_gateway.rs 101:5, 108:5
- src/free_reader_http.rs 66:5
- src/guest_reading_pilot.rs 58:5
- src/moderation_overdue_worker.rs 29:1
- src/paid_author_bootstrap.rs 24:1
- src/paid_author_publish.rs 65:5
- src/recommendation_http/visits.rs 16:1, 41:1
- src/recommendation_worker/returns.rs 2:1, 6:1
- src/ril.rs 110:1
- src/runtime_diagnostics/worker_runtime.rs 112:1
- src/seo_http/chapter_delivery.rs 37:5, 41:5, 45:5, 49:5
- src/seo_http/chapter_page.rs 40:5
- src/worker_health.rs 72:1
- src/yandex_cdn_purge.rs 120:5, 128:5

## Final accounting and gates

112 original Web candidates classified: five proposed corrections,
107 retained. Original const queue 529/529 classified: 58 proposed
removals (53 accepted, five pending), 471 intentionally retained.
Original entire Syntax/API queue 892/892 classified: 168 proposed
removals (163 accepted, five pending), 724 original retained.
Three newly eligible candidates already reviewed and retained
separately (Support admin, Commerce direct-purchase entitlement,
Traffic rollup record_flow). Therefore actual accepted diagnostics
732 and const 479; expected 727 and 474 respectively after this
tranche, subject to fresh compiler evidence. Do not equate complete
review with all warnings removed. No measured speedup claim.
No SQL, schema, policy, dependency, lint allowance or deployment
changes. Local cargo/rustfmt unavailable. Require full integration,
repository rules, applicable advisory workflows and all three
modernization profiles. After acceptance verify the complete
remaining queue and document closure.
