# RUST-NUMERIC-05C / DROP-04b, DROP-07h, S023, S062

Baseline: Production audit 48298878880 / artifact 16282826115.
Base main 8f07eac5a183967645e4f59e5979b89cea8a864c.
This slice addresses 25 original Books diagnostic coordinates:

| Path under crates/books/src/repositories | Coordinates |
| --- | ---: |
| free_s3_publish/direct_finalize.rs | 20 |
| free_expected_inventory.rs | 1 |
| free_key_quarantine.rs | 3 |
| free_key_quarantine/retirement.rs | 1 |
| Total | 25 |

Direct PACK finalization converts the bounded chapter count to i32
once, uses the widened i64 count for successful replay verification,
and checks reservation indices and sizes. Convert manifest, pack and
seek-table sizes, then frame sizes and offsets, before BIGINT binding.
Preserve existing error variants, immutable receipt checks, lease
fencing, append-only imports, and one transaction for all publication
pointers, generations, batch and job success.

Inventory checks signed-to-unsigned size conversion. Quarantine entry,
recheck and retirement recording check size conversions without changing
the exact version, ETag, digest, backup evidence, 24-hour delay, reference
checks or durable key fences. No physical delete operation is added.

Added negative controls in existing PostgreSQL test files: six malformed
direct PACK descriptor fields set to u64::MAX and no materialized chapters;
quarantine sizes 0, cap+1, and u64::MAX rejected on entry, recheck, and
retirement recording, with no new fence. The direct PACK receipt is a
synthetic B fixture; these are not real S3 proof tests and earlier
validation can reject it before the new conversion is reached. Existing
real PG/S3 regressions remain required.

Nine baseline coordinates in direct_stage.rs overlap #1659, including
four usize-to-i32 expressions and a size binding. Existing limits bound
these casts. Defer edits until the integrated version is available.
No shared API, format, SQL, schema, dependencies, or CI policy changes.
No lint suppression or deploy. Most previous conversions were bounded;
the prepared changes are defensive hardening, not confirmed defects.

Cumulative Books: 98/98 source-path coordinates classified, 89 prepared
corrections and nine integration-deferred; 109 separate test positions
remain for individual review. Required CI, including formatting, must
pass before integration. Actual lint reductions require an integrated
audit. No merge in this slice.
