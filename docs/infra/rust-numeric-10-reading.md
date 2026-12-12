# RUST-NUMERIC-10 / C-01, C-03, C-04, C-05, S018, RIL: Reading

Original Production audit 48298878880 / artifact 16282826115.
Base main c8894ffdf41083d13fb3c39dd36e9204a80325c2 includes #1632.
All 53 original numeric diagnostic coordinates classified: 38 prepared
corrections (17 source, 21 separate test positions), 15 retained.

| Path under crates/reading | Prepared | Retained |
| --- | ---: | ---: |
| src/domain/protected_text.rs | 0 | 1 |
| src/repositories/audience/canonical/mod.rs | 1 | 0 |
| src/repositories/audience/canonical/rank.rs | 1 | 0 |
| src/repositories/audience/time.rs | 1 | 0 |
| src/repositories/content_shape.rs | 4 | 0 |
| src/repositories/postgres/guest_access.rs | 2 | 0 |
| src/repositories/postgres/guest_excerpt.rs | 2 | 0 |
| src/services/audience/time.rs | 1 | 0 |
| src/services/notification_send_time.rs | 1 | 0 |
| src/services/paid_delivery.rs | 1 | 0 |
| src/services/progress.rs | 3 | 0 |
| tests/age_tier_reader_pg.rs | 5 | 0 |
| tests/audience_group_returns_pg.rs | 1 | 1 |
| tests/audience_catalog_pg/evidence.rs | 0 | 2 |
| tests/audience_pg/time.rs | 1 | 3 |
| tests/collection_retirement_pg.rs | 1 | 0 |
| tests/completion_pg.rs | 0 | 2 |
| tests/flow_capture_pg/activity.rs | 1 | 0 |
| tests/postgres_reading.rs | 9 | 0 |
| tests/ret00_resume_next_free_pg.rs | 0 | 6 |
| tests/seo_public_book_pg.rs | 3 | 0 |
| Total | 38 | 15 |

Preserve parser v1 and its exact UTF-16 grouping. Check signed block
length/index before building legacy inline Markdown shapes; preserve
the all-blank (0,0) last-readable sentinel and existing legacy shape
semantics rather than changing the manifest contract. Validate reading
positions through checked one-based indexing and compare completion
against the exact final readable block and UTF-16 offset. No new
completion event, entitlement, SQL write or client trust. Check signed
guest preview percentages only after the existing 10/20/30/50 allowlist.
Check signed URL TTL seconds without changing the existing 90-second
expiry or whole-second UTC serialization. The URL is still not an
entitlement; all existing ACL and storage checks remain required.

Report page limits and hour counts use checked conversions. Hour
aggregation checks expected UTC epochs, exclusive end and slot count;
missing evidence remains unknown rather than measured zero. Preserve
1/7/30/90-day periods and DST hour separation. Preferred send-hour
iteration uses a u8 range 0..24 zipped to the fixed 24 cells, preserving
the earlier tie policy and sample caps.

New unit regression controls cover inline shape UTF-16 with a
supplementary character, blank sentinel, extreme signed positions,
and overflowing report epoch boundaries. The latter is a pure
arithmetic fixture, not a supported PostgreSQL timestamp range.
Strengthened existing real PG tests for positive fixture IDs in age
and visibility assertions, TOC cursor windows, exact group/hour
counts and SEO visibility. Existing 501-chapter pagination, completion,
version, authorization and browser/S3 regressions remain mandatory.
No production behavior changes for valid inputs, dependency, API,
schema, SQL, privacy policy, lint suppression or deployment.

Retained positions: the protected font profile's u32 offset comes
from a fixed pinned repertoire (fewer than 512 entries within the PUA
range), covered by existing mapping fingerprints. Four bounded
period/index expressions in evidence/time fixtures use the explicitly
enumerated small periods and positions. The group weight fixture index
is bounded by the fixed book set. Two literal completion-length
diagnostics and six resume-next fixture diagnostics are exact short
UTF-16 string lengths. The remaining small time fixture conversions
are bounded by the approved periods. No arbitrary production
narrowing is justified by these fixture-specific invariants.

Global original audit after this draft: 872/931 classified,
469 prepared corrections, 403 retained, 59 outstanding
(Observability 35, other domains 24). Actual acceptance and measured
lint reduction require integrated CI/audit. Local compilation and
rustfmt not verified. Existing Notion registry not updated here.
