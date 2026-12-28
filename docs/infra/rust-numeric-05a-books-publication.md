# RUST-NUMERIC-05A / B-12, G-02, S023, S062: Books publication counts

Production baseline: modernization audit run 48298878880 / artifact 16282826115.
Base main 8f07eac5a183967645e4f59e5979b89cea8a864c.
Books has 207 original numeric positions: 98 source paths (including
inline tests), 109 separate test paths. This first slice addresses
28 source diagnostic coordinates, not 28 proven defects.

| Path under crates/books/src | Original positions addressed |
| --- | ---: |
| repositories/free_s3_publish/batch.rs | 6 |
| repositories/free_s3_publish/import_transport.rs | 4 |
| repositories/free_s3_publish/reserve_import.rs | 2 |
| repositories/free_s3_publish/edit.rs | 1 |
| repositories/free_s3_publish.rs | 2 |
| repositories/version_shape.rs | 2 |
| repositories/free_pack_sources.rs | 2 |
| repositories/guest_prefix/scheduler.rs | 1 |
| repositories/guest_prefix/sweep.rs | 2 |
| repositories/paid_storage/opening_finalize.rs | 1 |
| repositories/recommendation_policy.rs | 1 |
| repositories/revenue_shares.rs | 1 |
| services/chapter_display_order.rs | 1 |
| services/paid_free_opening.rs | 2 |
| Total | 28 |

## Behavior and bounds

Convert validated import counts before binding PostgreSQL integer fields.
Compare the stored batch count and reservation indices without lossy
casts. Reuse checked size conversions for SINGLE metadata and the
paid-to-free transition. Preserve existing mismatch/invalid errors,
leases, authorization, locks, transaction ordering, digest and fingerprint
representation, maximum chapter sizes, and append-only import semantics.

Retain the one-based UTF-16 block index and zero sentinel for whitespace-only
content. Keep the existing guest sweep cursor and page sizes (32/64).
Use checked counts for related books and active revenue share recipients.
Preserve the -1 unlimited opening sentinel, the existing bounded
opening budget, and chapter display order (no renumbering).

New tests cover UTF-16 surrogate pair coordinates and whitespace-only
sentinel, display rank assignment near i64::MAX, and finite opening
budgets up to i32::MAX with invalid negative inputs and over-debit.
Existing PG, S3, reader, and import acceptance tests remain mandatory.

No new dependency, shared contract, SQL change, migration, suppression,
or deployment. Previously validated conversions are defensive hardening,
not evidence of an exploitable bug. Rust compilation and rustfmt have
not yet been verified locally.

## Remaining work

179 Books positions remain outside this slice: 70 source and 109 separate
test positions. PACK catalog/activation/cutover/rollback and direct PACK
finalization need dedicated geometry and transaction review. In particular
the nine original direct_stage.rs positions overlap PR #1659, so defer
changes there until integration. Do not equate baseline coordinates
addressed with a measured Clippy reduction. Re-run the combined audit
after CI and integration.
