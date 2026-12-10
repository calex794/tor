# RUST-SYNTAX-06E — Recommendations and Reading const review

## Evidence and scope

Production audit 48543291268, artifact 16404062435, tested
merge a00c05bc18f26a127e41577cbbe8176a0888d768 of pending #1726.
Compare unique primary function signatures against artifact
16401364166: eight expected removals, one newly eligible
RollupDelta::record_flow in traffic_behavior/src/domain/rollup.rs.
Retain that mutable runtime aggregate operation; three additional
policy/state candidates now tracked separately from original 529.
Compiler exit 0, syntax/API 755, const 502. Integration acceptance
of #1726 is still pending. This branch is based on accepted main
1f36053b7536faaa20b301bcb704d6834f4f8f63, and does not include pending #1726.
Its Rust paths do not overlap with #1726.

The Recommendations (41) and Reading (43) diagnostics are
unchanged. Classify them by actual reported function signature
and intended API contract. Convert only nine stable representation
mappings in eight files, verify the exact original production
bodies and add eight tests with actual const initializers.
No production behavior, eligibility, query, evidence, experiment,
authorization, runtime collection, resource or fixture changes.

## Selected conversions

| Path (relative to crates/) | Original line | Count | Contract |
| --- | ---: | ---: | --- |
| recommendations/src/domain/exposure.rs | 111 | 1 | Observation-class labels |
| recommendations/src/domain/feedback.rs | 31,147 | 2 | Surface and organic-source labels |
| recommendations/src/repositories/book_stars.rs | 22 | 1 | Rating-kind wire label |
| recommendations/src/repositories/postgres.rs | 76 | 1 | Ranking outcome wire label |
| recommendations/src/services/audience/groups.rs | 16 | 1 | Group discovery kind label |
| recommendations/src/services/surprise_schedule.rs | 80 | 1 | Experiment arm label, not assignment policy |
| reading/src/services/audience/canonical.rs | 24 | 1 | Canonical dimension key |
| reading/src/services/group_book_returns.rs | 15 | 1 | Group return kind label |

## Retained (75)

All remaining candidates are deliberately ordinary functions.
For retained candidates, the decision is based on the diagnostic
signature and role, not an assertion that the compiler could not
make them const. Resource constructors, mutable configuration,
live evidence, evolving policy and runtime fixtures do not benefit
from a new compile-time API commitment.

### recommendations (34)

Paths relative to crates/recommendations/.

| Path | Original lines | Count | Reason |
| --- | --- | ---: | --- |
| src/domain/exposure_health.rs | 9 | 1 | Live failure evidence |
| src/domain/feedback.rs | 60,115,174 | 3 | Qualification policy, runtime response initialization and observation evaluation |
| src/repositories/achievements.rs | 42 | 1 | PgPool constructor |
| src/repositories/audience.rs | 19 | 1 | PgPool constructor |
| src/repositories/book_stars.rs | 73 | 1 | PgPool constructor |
| src/repositories/exposure/health.rs | 14 | 1 | PgPool constructor |
| src/repositories/exposure/health/lifecycle.rs | 143 | 1 | Health-counter validation policy |
| src/repositories/exposure/mod.rs | 19 | 1 | PgPool constructor |
| src/repositories/feedback/mod.rs | 35 | 1 | PgPool constructor |
| src/repositories/flow_funnel.rs | 22 | 1 | PgPool constructor |
| src/repositories/flow_signals.rs | 40,66 | 2 | Staleness policy and PgPool constructor |
| src/repositories/postgres.rs | 92 | 1 | PgPool constructor |
| src/repositories/surprises/mod.rs | 14 | 1 | PgPool constructor |
| src/repositories/visits.rs | 16 | 1 | PgPool constructor |
| src/services/book_ratings.rs | 28,32 | 2 | Runtime repository and actor binding |
| src/services/feedback.rs | 13 | 1 | Actor validation policy |
| src/services/flow_signals/evaluate.rs | 22,25,28 | 3 | Runtime evaluation decisions |
| src/services/flow_signals/types.rs | 113,167 | 2 | Runtime evidence and completeness policy |
| src/services/ranking.rs | 170 | 1 | Runtime ranking-state constructor |
| tests/analytics_invalidation_pg/fixtures.rs | 227,237,246 | 3 | Fixture measurements |
| tests/audience_books_pg.rs | 139 | 1 | Fixture measurements |
| tests/audience_groups_pg.rs | 131 | 1 | Fixture measurements |
| tests/audience_sources_pg.rs | 162 | 1 | Fixture measurements |
| tests/catalog_feed_pg/contextual_scale/adapt_compare.rs | 36 | 1 | Fixture policy |
| tests/flow_genres_pg.rs | 134 | 1 | Fixture filter |

### reading (41)

Paths relative to crates/reading/.

| Path | Original lines | Count | Reason |
| --- | --- | ---: | --- |
| src/domain/protected_text.rs | 67 | 1 | Runtime protected-font expectation |
| src/repositories/audience.rs | 22 | 1 | PgPool constructor |
| src/repositories/book_follows.rs | 19,26 | 2 | Pool and collection configuration |
| src/repositories/book_likes.rs | 28 | 1 | PgPool constructor |
| src/repositories/book_stats.rs | 88 | 1 | PgPool constructor |
| src/repositories/chapter_thanks.rs | 26 | 1 | PgPool constructor |
| src/repositories/demand.rs | 23 | 1 | PgPool constructor |
| src/repositories/flow_capture.rs | 32 | 1 | PgPool constructor |
| src/repositories/follow_updates.rs | 70 | 1 | PgPool constructor |
| src/repositories/free_open_capture.rs | 11 | 1 | PgPool constructor |
| src/repositories/free_s3_ref.rs | 27 | 1 | PgPool constructor |
| src/repositories/library.rs | 20,27 | 2 | Pool and collection configuration |
| src/repositories/notification_email_consent.rs | 13 | 1 | PgPool constructor |
| src/repositories/notification_preferences.rs | 19 | 1 | PgPool constructor |
| src/repositories/notification_send_time.rs | 14 | 1 | PgPool constructor |
| src/repositories/postgres.rs | 17 | 1 | PgPool constructor |
| src/repositories/progress.rs | 15,24,29,34 | 4 | Pool and collection configuration |
| src/repositories/protected_fonts.rs | 72 | 1 | Runtime protected font bytes |
| src/repositories/returns.rs | 47 | 1 | PgPool constructor |
| src/repositories/sync.rs | 19,28,33,38 | 4 | Pool and collection configuration |
| src/services/audience/canonical.rs | 45 | 1 | Runtime query descriptor |
| src/services/mod.rs | 88 | 1 | Live continuation descriptor |
| src/services/paid_delivery.rs | 55 | 1 | Runtime denial construction |
| src/services/paid_delivery/free_assets.rs | 46 | 1 | Runtime encrypted-object evidence |
| src/services/returns.rs | 49 | 1 | Reporting-window validation policy |
| tests/audience_book_returns_pg/fixtures.rs | 15 | 1 | Runtime fixture |
| tests/audience_group_returns_pg.rs | 107 | 1 | Fixture weighting |
| tests/audience_pg.rs | 136 | 1 | Fixture counts |
| tests/audience_pg/time/fixture.rs | 76 | 1 | Fixture counts |
| tests/audience_returns_pg.rs | 24 | 1 | Runtime fixture |
| tests/collection_retirement_pg/fixtures.rs | 110 | 1 | Runtime fixture |
| tests/flow_capture_pg/fixtures.rs | 136 | 1 | Runtime fixture |
| tests/paid_grant_contract.rs | 93 | 1 | Runtime mock repository |

## Accounting and gates

This tranche: 84 original candidates, nine proposed removals,
75 retained. Original const queue through pending 06C/D:
257/529 classified, 39 proposed (22 accepted, 17 pending),
218 retained, 272 outstanding. Three new candidates retained
separately. Original overall syntax: 620/892 classified,
149 proposed (132 accepted, 17 pending), 471 retained, 272 open.
Accepted-main forecast for this branch alone: syntax 753, const 500.
Combined with #1726's measured audit: syntax 746, const 493,
subject to exact compiler evidence and any newly eligible functions.
No local compiler or rustfmt verification; require full exact-head
Integration CI, repository rules, relevant recommendation acceptance
and modernization audit in three profiles. No lint suppression,
dependencies, SQL, schema, deployment or speedup claim.
