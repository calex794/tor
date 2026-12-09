# RUST-NUMERIC-06D2 / B-05, C-01, S025, S058, S059, REC: Web test oracles

Original Production audit run 48298878880 / artifact 16282826115.
Base main 0e3815d4542ca1f183982288da3a34d6c14320c6 (Cargo resolver 3).
Reviewed all remaining 89 Web test-bench-example coordinates across
39 files. Prepare 31 corrections across 13 test files and one
operator example; retain 58 with bounded fixture rationale.

| Path under crates/web | Prepared | Retained |
| --- | ---: | ---: |
| examples/drop_inventory_audit.rs | 1 | 0 |
| tests/audience_book_returns_http_pg.rs | 0 | 2 |
| tests/audience_group_returns_http_pg.rs | 1 | 4 |
| tests/audience_hours_http_pg/reading_time.rs | 0 | 1 |
| tests/audience_returns_http_pg.rs | 0 | 2 |
| tests/auth_postgres/c06_cases.rs | 0 | 2 |
| tests/auth_postgres/h_cover_cases.rs | 1 | 0 |
| tests/auth_postgres/owner_toc_cases.rs | 0 | 1 |
| tests/auth_spray_http_pg.rs | 0 | 1 |
| tests/moderation_books_pg.rs | 5 | 2 |
| tests/paid_author_pg.rs | 0 | 5 |
| tests/paid_author_pg/d001_paid_attachment_race.rs | 0 | 5 |
| tests/paid_author_pg/d001_paid_swap_attachment_race.rs | 0 | 3 |
| tests/paid_author_pg/fnd00_assets.rs | 0 | 1 |
| tests/paid_author_pg/fnd00_bodyless.rs | 0 | 6 |
| tests/paid_author_pg/fnd00_http.rs | 0 | 1 |
| tests/paid_grants_s3_pg/asset_fixture.rs | 0 | 1 |
| tests/paid_grants_s3_pg/drop_u_current_encrypted.rs | 0 | 1 |
| tests/paid_grants_s3_pg/drop_u_encrypted_assets.rs | 0 | 1 |
| tests/paid_grants_s3_pg/drop_u_guest_prefix.rs | 4 | 0 |
| tests/paid_grants_s3_pg/drop_u_pack_catalog.rs | 0 | 1 |
| tests/paid_grants_s3_pg/drop_u_seo_source.rs | 3 | 0 |
| tests/paid_grants_s3_pg/opening_superseded_bound.rs | 0 | 2 |
| tests/paid_grants_s3_pg/opening_trusted_source.rs | 0 | 1 |
| tests/paid_grants_s3_pg/opening_two_configured.rs | 0 | 1 |
| tests/paid_scheduled_author_pg.rs | 0 | 3 |
| tests/recommendation_share_admin_pg.rs | 5 | 0 |
| tests/ret01_import_follow_http_pg.rs | 0 | 2 |
| tests/s059_background_pg.rs | 1 | 0 |
| tests/s059_background_pg/support.rs | 1 | 0 |
| tests/scheduled_release_http_pg.rs | 1 | 3 |
| tests/scheduled_release_http_pg/bulk_publish.rs | 0 | 1 |
| tests/scheduled_release_http_pg/bulk_schedule.rs | 0 | 1 |
| tests/scheduled_release_http_pg/guest_access_decision.rs | 3 | 2 |
| tests/scheduled_release_http_pg/guest_access_text.rs | 3 | 0 |
| tests/scheduled_release_http_pg/guest_prefix_outbox.rs | 0 | 1 |
| tests/scheduled_release_http_pg/guest_prefix_publication.rs | 0 | 1 |
| tests/scheduled_release_http_pg/seo_chapter_checkpoint.rs | 1 | 0 |
| tests/scheduled_release_http_pg/seo_chapter_sitemap.rs | 1 | 0 |
| Total | 31 | 58 |

Check actual book IDs before negative public catalogue assertions:
moderation and scheduled release fixtures must refer to valid positive
IDs. Otherwise denial could be incorrectly attributed to the policy.
Check exact signed lengths in test cover and disk import adapters.
Check durable guest-preview percentage, chapter/version expectations,
SEO shard and background match counts. Recommendation share tests
must fail on unrepresentable database fields instead of narrowing
them to i32 and potentially accepting wrapped percentages.
The operator inventory example checks the Unix timestamp before
passing it into the scanner. No changes to runtime library source.

Retained positions: six approximate audience return percentage
conversions preserve the existing one-decimal display rounding.
The fixed audience loops and day windows, literal UTF-16 lengths,
and synthetic modulo-two IP octet are bounded. Other retained
casts predominantly use positive freshly inserted PostgreSQL IDs
passed into successful authoring requests, or successful read
assertions. Existing typed positive-ID validation and success
assertions remain in place. These are fixture-specific rationales,
not permission for arbitrary unchecked production conversions.

Preserve SQL, privacy/ACL policy, paid edition pinning, guest
preview, publication scheduling, recommendation configuration,
real PG/S3/HTTP test scenarios and all existing assertions. No
suppression, skipped tests, schema, dependency, API or deploy changes.
Require Repository rules and Integration CI against current main.
No local compilation or rustfmt verification.

Original Web source/test audit now complete: 261/261 classified,
127 prepared corrections (44 source, 83 tests/examples), 134
retained (26 source, 108 tests/examples). Global original queue:
621/931 classified, 319 prepared (202 merged at #1683 checkpoint,
117 pending across four follow-up PRs), 302 retained, 310 outstanding.
These are baseline coordinates, not proven defects or measured new
diagnostic reductions. Repeat combined audit after acceptance.
