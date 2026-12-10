# RUST-SYNTAX-06C — const search and traffic mappings

## Accepted baseline

#1722 consolidated 06A and 06B, exact head
d7e25193b775fa3602d1eb8ddec279828657699e, tested merge
3c63474741cca2c0074e2c39e43372d7df40b0e3, tree
1cc92e53766c44da95be3add54303f8ba16987c5. All four workflows
passed: Integration CI 25/25, compiler audit 4/4, repository
rules and PERF-STATIC. Accepted main 1f36053b7536faaa20b301bcb704d6834f4f8f63
has the identical tree. #1724 is merged by ancestry.
Production audit 48539166893, artifact 16401364166: syntax/API
762, missing_const_for_fn 509, memory/work 69, numeric 413,
resource lifetime 38, all profiles successful. Previous forecast
760/507 was two warnings low: 22 original const sites were
removed, and two additional candidates appeared when PositiveId
construction/access became const. Raw diagnostic signature
comparison against original artifact 16354406272 identifies
both below; keep these new coordinates separate from the
original 529-site review denominator.

## Original queue review

All 74 original missing_const_for_fn coordinates in Social (21),
Search (22), Traffic behavior (31) were reviewed against raw
Cargo diagnostic source spans and the unchanged source contexts.
Only stable representation mappings are made const. Runtime
authorization, policy, evidence, configuration and resource
construction remain ordinary functions.

### Selected (8)

Paths relative to crates/, coordinates from original Production
artifact 16354406272. Exact source blobs verified on accepted main.

| Path | Lines | Count | Contract |
| --- | --- | ---: | --- |
| search/src/domain/mod.rs | 40 | 1 | Stable catalog sort labels |
| search/src/domain/public_pages.rs | 20 | 1 | Fixed page-slot storage codes |
| search/src/domain/seo.rs | 105 | 1 | Exact robots metadata labels |
| search/src/domain/seo_analytics.rs | 21,44 | 2 | Provider and error codes |
| search/src/repositories/catalog.rs | 209 | 1 | Private lowercase hexadecimal cursor decoder |
| traffic_behavior/src/domain/flow.rs | 42,56 | 2 | Stable bounded aggregate surface/source indices |

Production changes only the const qualifiers. Six unit tests
exercise actual const initializers and existing exact values,
invalid slots/cursor bytes, rejected non-HTML route surfaces and
fixed source dimensions. No change to SEO access decisions,
queries, cursor grammar, error mapping, source attribution,
collection or consent policy.

### Retained: Social (21)

Twenty runtime repository/service constructors and one validation
policy. No useful const construction for live resources.

| Path | Lines | Count |
| --- | --- | ---: |
| social/src/repositories/admin_mail.rs | 90 | 1 |
| social/src/repositories/book_collections.rs | 64 | 1 |
| social/src/repositories/book_comment_appeals.rs | 54 | 1 |
| social/src/repositories/book_content_reports.rs | 62 | 1 |
| social/src/repositories/book_rooms.rs | 87 | 1 |
| social/src/repositories/book_share_reports.rs | 46 | 1 |
| social/src/repositories/book_shares.rs | 54 | 1 |
| social/src/repositories/collection_feedback.rs | 29 | 1 |
| social/src/repositories/creator_follows.rs | 47 | 1 |
| social/src/repositories/free_comment_appeals.rs | 57 | 1 |
| social/src/repositories/free_comment_reports.rs | 105 | 1 |
| social/src/repositories/free_comment_reviews.rs | 59 | 1 |
| social/src/repositories/friendships.rs | 25,29 | 2 |
| social/src/repositories/group_mail.rs | 43 | 1 |
| social/src/repositories/mail.rs | 46 | 1 |
| social/src/repositories/notifications.rs | 111 | 1 |
| social/src/repositories/paid_comment_appeals.rs | 57 | 1 |
| social/src/repositories/paid_comment_reports.rs | 13 | 1 |
| social/src/repositories/paid_comment_reviews.rs | 59 | 1 |
| social/src/services/mod.rs | 55 | 1 |

### Retained: Search (16)

| Path | Lines | Count | Reason |
| --- | --- | ---: | --- |
| search/src/api/mod.rs | 65 | 1 | HTTP error response construction |
| search/src/domain/public_pages.rs | 46 | 1 | Runtime evidence target construction |
| search/src/domain/seo_analytics.rs | 27,107 | 2 | Provider calendar policy and live evidence availability |
| search/src/domain/seo_urls.rs | 20,48 | 2 | Runtime validated URL IDs; no public const constructor |
| search/src/repositories/mod.rs | 31 | 1 | Runtime pool/reader context |
| search/src/repositories/public_pages.rs | 13 | 1 | Runtime pool |
| search/src/repositories/seo_analytics/mod.rs | 13 | 1 | Runtime pool |
| search/src/repositories/seo_chapter_checkpoint.rs | 15 | 1 | Live evidence window |
| search/src/repositories/showcases.rs | 17 | 1 | Runtime pool |
| search/src/services/catalog_taxonomy.rs | 12 | 1 | Runtime taxonomy allocation ownership |
| search/src/services/seo.rs | 17,105,114 | 3 | Runtime SEO mode and decisions |
| search/tests/seo_policy.rs | 8 | 1 | Runtime fixture |

### Retained: Traffic behavior (29)

| Path | Lines | Count | Reason |
| --- | --- | ---: | --- |
| traffic_behavior/src/domain/flow.rs | 147 | 1 | Live eviction counter |
| traffic_behavior/src/domain/html_health.rs | 10,50 | 2 | Drain witness and health policy |
| traffic_behavior/src/domain/mod.rs | 88,114,141,161,198,202,206,210,214 | 9 | Runtime classification thresholds, HMAC identity and aggregate evidence |
| traffic_behavior/src/domain/observed_flow.rs | 84 | 1 | Live discard counter |
| traffic_behavior/src/domain/paths.rs | 78,267 | 2 | Runtime path-report evidence |
| traffic_behavior/src/domain/rollup.rs | 105,126,228 | 3 | Mutable aggregation and live capped counter |
| traffic_behavior/src/repositories/audience.rs | 15 | 1 | Runtime pool |
| traffic_behavior/src/repositories/html_health.rs | 20 | 1 | Runtime pool |
| traffic_behavior/src/repositories/postgres.rs | 33 | 1 | Runtime pool |
| traffic_behavior/src/services/audience.rs | 22 | 1 | Reporting-window policy |
| traffic_behavior/src/services/html_pump.rs | 42,45 | 2 | Live checkpoint state |
| traffic_behavior/src/services/observed_audience.rs | 19 | 1 | Reporting-window policy |
| traffic_behavior/src/services/recorder/flow_health.rs | 34 | 1 | Runtime Instant evidence |
| traffic_behavior/tests/ril_rollups_pg/health.rs | 17,26 | 2 | Live fixture |
| traffic_behavior/tests/ril_rollups_pg/observed.rs | 116 | 1 | Live fixture |

### New candidates (2), intentionally retained

- support/src/services/mod.rs:78, SupportService::admin: keep
  administrator policy as runtime logic; no permission change.
- commerce/src/services/entitlements.rs:20, decide_direct_purchase:
  retain the runtime entitlement policy; verified purchase, legal
  hold, deletion, refund and exact-edition checks are unchanged.

Neither is part of the original 529-site denominator. No edits to
these functions or their tests.

## Accounting and gates

74 original candidates classified: 8 proposed removals, 66 retained.
With 06A and 06B, 140/529 original const candidates classified,
30 proposed removals (22 accepted, 8 pending), 110 retained,
389 original candidates outstanding. Two additional newly
eligible functions also reviewed and retained. Original overall
Syntax/API queue 503/892 classified; 140 proposed removals
(132 accepted, 8 pending), 363 original retained. Actual net
diagnostic reduction at baseline 892 -> 762 (130), not 132.
Expected 762 -> 754 syntax/API and 509 -> 501 missing_const_for_fn
if new audit reports no additional differences. This is a forecast.
Six changed Rust files, maximum 411 lines. No dependencies, SQL,
schema, runtime policy, lint suppression or deployment changes.
No measured runtime acceleration claimed. Local rustfmt and cargo
not available. Require exact full integration, repository rules,
relevant advisory workflows and all three modernization profiles.
