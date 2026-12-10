# RUST-NUMERIC-08 / F-03, F-04, SEO-06, FLOW SEO: Search

Original Production audit 48298878880 / artifact 16282826115.
Accepted checkpoint #1685's Production audit 48394695518 / artifact
16331355025 exited successfully and measured 596 numeric diagnostics
(931 baseline, reduction 335). Its Search path/code counts remain 65.
Post-merge Integration CI 48401605878 succeeded.
Base 9baca61d6fd28b123ca81ed99b813bd6efa78b35 includes #1688.

All 65 original Search positions classified: 55 prepared corrections
(12 source, 43 separate tests), ten retained source diagnostics.

| Path under crates/search | Prepared | Retained |
| --- | ---: | ---: |
| src/domain/public_pages.rs | 0 | 5 |
| src/repositories/public_pages/report.rs | 1 | 0 |
| src/repositories/public_pages/save.rs | 1 | 0 |
| src/repositories/seo_analytics/mod.rs | 4 | 0 |
| src/repositories/seo_chapter_candidates.rs | 3 | 0 |
| src/repositories/seo_chapter_evidence.rs | 3 | 0 |
| src/repositories/seo_provider/parse.rs | 0 | 5 |
| tests/actor_catalog_age_pg.rs | 2 | 0 |
| tests/f03_unicode_pg.rs | 2 | 0 |
| tests/perf233_projection_pg.rs | 3 | 0 |
| tests/search_pg.rs | 8 | 0 |
| tests/seo_pg.rs | 28 | 0 |
| Total | 55 | 10 |

Reject invalid persisted HTTP statuses instead of narrowing signed values
into an apparent confirmed response. Keep 100..599 and existing
lease/revision/eligibility rules. Convert saved status and SEO snapshot
totals and row counts with checked PostgreSQL SMALLINT/BIGINT conversions.
Check exact signed chapter, book and version IDs at candidate/evidence
decoding, preserving existing positive-ID and policy-revision validation.

Additional finding outside the original numeric diagnostic queue:
Snapshot::validate previously added page count and omitted_rows before
checking omitted_rows <= provider_rows. With a nonempty snapshot and
omitted_rows=u64::MAX this could overflow (panic under overflow checks).
Reject excessive omitted_rows first and compare against the remaining
provider row budget using safe subtraction. Valid snapshots behave
identically. New unit and real PostgreSQL regression controls check
extreme counts and invalid metadata followed by successful completion
of the same still-valid job.

Provider count decoding now takes exact JSON u64 integers directly.
Preserve integral decimal/exponent compatibility and the 10^12 cap.
The three retained float casts are guarded by finite/nonnegative,
integrality and maximum checks; a compile-time guard keeps MAX_COUNT
within the exactly representable integer range of f64. The two retained
float equality checks intentionally reject conflicting duplicate provider
values, not approximate estimates. No epsilon comparison. The decimal
fallback still uses serde_json's existing f64 representation; this
does not claim exact parsing of arbitrary raw decimal lexemes.
The five public-page report count casts are bounded by the four-slot
candidate producer and saved-result query; no API/type/layout change.

All 43 separate test positions now use checked conversions or reuse
checked fixture IDs. In particular, negative visibility assertions
cannot silently wrap a malformed identifier into a different lookup.
Keep all existing SQL, assertions, access policies, rankings, search
pagination, provider limits and transaction/lease boundaries. New unit
tests cover status codes, integral count limits, overflow metadata.
Existing PG regressions plus the strengthened SEO job test are required.
No local cargo or rustfmt available. No lint suppression, schema,
dependency or public API change. search_pg.rs remains 999 source lines;
CI formatting and file-cap checks are required. No merge or deploy.
Existing Notion registry not updated in this slice.

Global original queue: 761/931 classified, 390 prepared (335 merged at
the accepted numeric checkpoint, 55 pending), 371 retained, 170
outstanding. Actual new reduction requires another integrated audit.
