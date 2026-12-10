# RUST-SYNTAX-06C — Social and Search const review

## Evidence

Production audit 48539166893, artifact 16401364166; exact tested merge
3c63474741cca2c0074e2c39e43372d7df40b0e3 and accepted main
1f36053b7536faaa20b301bcb704d6834f4f8f63 share tree
1cc92e53766c44da95be3add54303f8ba16987c5. All 22 intended const
diagnostics from 06A/B disappeared; two new policy-function candidates
appeared through const-capable PositiveId constructors/getters. Actual
syntax/API count 762, missing_const_for_fn 509, cargo exit 0.
Deduplicate primary coordinates from cargo.jsonl and compare original
artifact 16393140690. The Social (21) and Search (22) original coordinates
are unchanged. Review those 43 functions; do not make runtime service
constructors or evolving policy const merely to suppress a lint.

## Selected conversions (8)

Paths relative to crates/search/; original Production line numbers.

| Path | Lines | Count | Reason |
| --- | --- | ---: | --- |
| src/domain/mod.rs | 40 | 1 | Stable catalog sort labels |
| src/domain/public_pages.rs | 20 | 1 | Persisted probe slot codes |
| src/domain/seo.rs | 105 | 1 | Exact robots meta labels, not indexing policy |
| src/domain/seo_analytics.rs | 21,44 | 2 | Stable provider and error-code labels |
| src/domain/seo_urls.rs | 20,48 | 2 | Canonical typed ID getters |
| src/repositories/catalog.rs | 209 | 1 | Private strict lowercase hex-nibble mapping |

Only const qualifiers change in production functions. Six unit tests
exercise actual const initializers for all eight functions, assert
existing labels and discriminants, invalid slot codes, typed ID
boundaries, and exact hex values/rejections. No change to query
parameters, cursor validation, visibility, SEO policy, HTTP errors,
provider time zones, or persistence. Existing tests remain intact.
Place new test modules after production items.

## Intentional retention: Search (14)

| Path | Line | Reason |
| --- | ---: | --- |
| src/api/mod.rs | 65 | Runtime HTTP error mapping |
| src/domain/public_pages.rs | 46 | Runtime target construction |
| src/domain/seo_analytics.rs | 27 | Provider calendar/configuration policy |
| src/domain/seo_analytics.rs | 107 | Runtime snapshot availability |
| src/repositories/mod.rs | 31 | PgPool constructor |
| src/repositories/public_pages.rs | 13 | PgPool constructor |
| src/repositories/seo_analytics/mod.rs | 13 | PgPool constructor |
| src/repositories/seo_chapter_checkpoint.rs | 15 | Runtime evidence-window accessor |
| src/repositories/showcases.rs | 17 | PgPool constructor |
| src/services/catalog_taxonomy.rs | 12 | Runtime allocated taxonomy construction |
| src/services/seo.rs | 17 | Runtime site/mode policy service |
| src/services/seo.rs | 105 | Runtime index decision construction |
| src/services/seo.rs | 114 | Runtime denied-indexing policy |
| tests/seo_policy.rs | 8 | Runtime fixture |

## Intentional retention: Social (21)

Paths relative to crates/social/. All 19 PgPool constructors, one
generic service constructor and one peer-validation function remain
runtime APIs. This preserves flexibility in resource setup and policy.

| Path | Line | Reason |
| --- | ---: | --- |
| src/repositories/admin_mail.rs | 90 | PgPool constructor |
| src/repositories/book_collections.rs | 64 | PgPool constructor |
| src/repositories/book_comment_appeals.rs | 54 | PgPool constructor |
| src/repositories/book_content_reports.rs | 62 | PgPool constructor |
| src/repositories/book_rooms.rs | 87 | PgPool constructor |
| src/repositories/book_share_reports.rs | 46 | PgPool constructor |
| src/repositories/book_shares.rs | 54 | PgPool constructor |
| src/repositories/collection_feedback.rs | 29 | PgPool constructor |
| src/repositories/creator_follows.rs | 47 | PgPool constructor |
| src/repositories/free_comment_appeals.rs | 57 | PgPool constructor |
| src/repositories/free_comment_reports.rs | 105 | PgPool constructor |
| src/repositories/free_comment_reviews.rs | 59 | PgPool constructor |
| src/repositories/friendships.rs | 25 | PgPool constructor |
| src/repositories/friendships.rs | 29 | Runtime peer validation policy |
| src/repositories/group_mail.rs | 43 | PgPool constructor |
| src/repositories/mail.rs | 46 | PgPool constructor |
| src/repositories/notifications.rs | 111 | PgPool constructor |
| src/repositories/paid_comment_appeals.rs | 57 | PgPool constructor |
| src/repositories/paid_comment_reports.rs | 13 | PgPool constructor |
| src/repositories/paid_comment_reviews.rs | 59 | PgPool constructor |
| src/services/mod.rs | 55 | Generic runtime repository service constructor |

## Newly surfaced candidates (outside original denominator)

The earlier accepted changes to PositiveId::new/get allowed Clippy
to additionally suggest these functions. Review exact bodies; retain
both as runtime policy, without code changes or lint allowances:

- commerce/src/services/entitlements.rs:20, decide_direct_purchase —
  authoritative purchase, revocation, legal block, hold, and pinned
  edition access decisions.
- support/src/services/mod.rs:78, SupportService::admin — verified
  runtime administrator authorization check.

The original 529-candidate denominator is unchanged; account for the
two new retained positions separately. This package reviews 43 original
positions: eight proposed removals, 35 retained. Cumulative original
const queue: 109/529 classified, 30 proposed removals (22 accepted,
eight pending), 79 retained, 420 outstanding. With the two additional
positions the actual retained const count is 81. Original Syntax/API:
472/892 classified, 140 proposed removals (132 accepted, eight pending),
332 retained, 420 outstanding. Expected fresh production counts: syntax
754 and const 501, subject to complete compiler evidence and any further
new candidates. No performance claim. No new dependencies, SQL, schema,
lint suppression or deployment. Local compiler/rustfmt unavailable;
require full exact-head Integration CI, repository rules and three
advisory profiles.
