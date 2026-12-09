# RUST-NUMERIC-06A / S023, S062, B-12: Web request boundaries

Baseline: Production audit 48298878880 / artifact 16282826115.
Base main 8f07eac5a183967645e4f59e5979b89cea8a864c.
Web: 261 original numeric diagnostic coordinates, 70 source paths
(including inline unit tests), 191 separate test paths.

| Path under crates/web/src | Original positions addressed |
| --- | ---: |
| auth/batch_checkout_browser.rs | 2 |
| auth/sync_actions.rs | 3 |
| author_chapter_http.rs | 1 |
| author_chapter_http/free_editor.rs | 2 |
| chapter_import_queue_http.rs | 6 |
| chapter_import_worker.rs | 1 |
| free_author_publish/pack_direct.rs | 1 |
| auth/book_origin_metadata/chapter_order/bulk_schedule_form.rs | 2 |
| Total | 18 |

Use explicit checked reader ID conversions at existing positive-ID
boundaries. Compare the exact reader version against the checked signed
version. Reuse the validated request's book ID rather than converting
back from u64. Preserve owner checks, session authorization, CSRF,
access restrictions, HTTP statuses for previously valid inputs, and
reader position coordinates.

Convert validated import source length and chapter count once, before
S3 or job lookup, and reuse for replay and enqueue. The existing
700000-byte source and 500-chapter limits remain unchanged. Reject an
unrepresentable count rather than relying on a sign-changing usize
conversion when matching parsed chapters to a durable claim. Preserve
fingerprint, epoch fencing, transport selection, and append-only behavior.

Compare positive bulk chapter range span against the existing usize
limit. Positive i32 endpoints make subtraction representable. Keep
the previous 2..=100 range semantics and separate list semantics.
Add unit test at i32::MAX for exactly the permitted number of chapters,
one over the limit, reversed endpoints and a singleton range.

No new public API, HTTP route, SQL, schema, dependencies, storage format,
authorization rule, or CI policy. Most previous casts had valid bounds;
these are defensive improvements, not 18 demonstrated vulnerabilities.
Require Integration CI, Repository rules and relevant checkout, sync,
authoring and import regressions. Local rustfmt and Rust compilation
were not available. Actual lint reduction requires an integrated audit.
Remaining Web positions: 52 source and 191 separate test diagnostics.
No merge or deployment in this slice.
