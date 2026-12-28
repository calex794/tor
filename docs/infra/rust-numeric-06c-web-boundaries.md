# RUST-NUMERIC-06C / E-08, B-12, G-05, S025, S062

Original Production audit: run 48298878880 / artifact 16282826115.
Current integrated base: 3dfcc3286aff7dceb27e0e598581b81f56c96d2a.
Combined checkpoint #1683 is merged and post-merge Integration CI
passed 25/25. Candidate #1685's Production audit (run 48369357884,
artifact 16316043857, evaluated merge SHA
5ef3576f454fefc2a924b1ff517b22f30d11a8f3) completed with cargo exit 0.
Numeric diagnostics 931 -> 706; total diagnostics 7391 -> 6891.
The audit includes the 23 deferred fixes, not yet accepted in main.
All 13 remaining original Web source-path positions classified here.

| Path under crates/web/src | Prepared | Retained |
| --- | ---: | ---: |
| auth/mail_book_previews.rs | 2 | 0 |
| auth/moderation_covers.rs | 1 | 0 |
| auth/package_covers.rs | 1 | 0 |
| auth/reset_queue/registration.rs | 1 | 0 |
| author_cover_http.rs | 1 | 0 |
| author_cover_http/package_cover.rs | 2 | 0 |
| book_follow_page/owner_toc.rs | 1 | 0 |
| pages/layer_storefront.rs | 1 | 0 |
| pages/public_catalog/cards.rs | 1 | 0 |
| auth/batch_checkout_browser/volume.rs | 0 | 1 |
| pages/tests.rs | 0 | 1 |
| Total | 11 | 2 |

Check signed book identifiers before private mail title lookup; retain
canonical positive i64 link syntax and actor-bound lookup rules. Compare
exact cover byte lengths using checked conversions and prepare sizes
before upload or reservation. Existing 8 MiB limits and SHA checks stay
unchanged. Check registration handoff's 100-entry budget; inconsistent
oversized resend counts fail before handoff. Preserve resend priority.
Avoid encoding an invalid owner TOC cursor. Compare Layer book counts
without sign-changing casts. For an unrepresentable catalog observation
ID, omit that observation rather than forwarding a wrapped ID; keep
the card itself unchanged. These malformed internal inputs are not
evidence of demonstrated production vulnerabilities.

New unit controls: maximum i64 canonical book link, values outside
signed range, zero, negative and noncanonical links; registration batch
counts 0, 99, 100, 101 and usize::MAX. Existing PG, S3, browser and mail
regressions remain mandatory. Retain the two inline test casts:
volume checkout fixture chapter numbers 1..=10 and paid chapter link
fixture numbers 1..=2. No production contract, SQL, schema, public route,
dependency, storage recipe or lint policy changes.

Original Web source-path audit now 70/70 classified, including the
three deferred positions prepared in #1685. Separate Web tests: 191
remaining. Global original queue: 430/931 classified (236 prepared
including 202 merged and 34 pending; 194 retained; 501 outstanding).
Do not conflate reviewed baseline positions with measured lint changes.
Compilation, formatting and new test outcomes for this slice require
CI. No merge or deployment.
