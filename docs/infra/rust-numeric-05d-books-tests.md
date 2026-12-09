# RUST-NUMERIC-05D / S020, S023, S062, D001

Baseline: Production audit 48298878880 / artifact 16282826115.
Base main 8f07eac5a183967645e4f59e5979b89cea8a864c.
The 109 separate Books test diagnostics span 28 files: 70 sign loss,
24 possible wrap, and 15 possible truncation. Reviewed the baseline
source at each diagnostic coordinate.

| Path under crates/books/tests | Prepared | Retained |
| --- | ---: | ---: |
| authoring_pg.rs | 0 | 7 |
| authoring_pg/chapter_display_order.rs | 0 | 5 |
| authoring_pg/chapter_display_order/bulk_archive.rs | 0 | 1 |
| authoring_pg/chapter_display_order/bulk_publish.rs | 0 | 3 |
| authoring_pg/chapter_display_order/bulk_schedule_change.rs | 0 | 1 |
| book_slot_frontier_pg.rs | 0 | 3 |
| book_slot_paid_release_pg.rs | 0 | 1 |
| book_slot_release_pg.rs | 0 | 10 |
| chapter_file_import_pg.rs | 0 | 1 |
| chapter_import_job_finalize_pg.rs | 0 | 1 |
| chapter_release_pg.rs | 0 | 7 |
| d001_logical_retention_pg.rs | 0 | 6 |
| d001_logical_retention_pg/single_admission_gate.rs | 1 | 0 |
| d001_logical_retention_pg/single_delivery_fence.rs | 3 | 0 |
| free_expected_inventory_pg.rs | 0 | 3 |
| free_expected_inventory_pg/pack_retention.rs | 0 | 1 |
| free_immediate_publish_pg.rs | 0 | 5 |
| free_import_transport_pg.rs | 0 | 1 |
| free_published_edit_pg.rs | 0 | 3 |
| free_published_edit_pg/guest_prefix.rs | 0 | 1 |
| free_published_edit_pg/guest_prefix_sweep.rs | 0 | 1 |
| free_s3_lifecycle_pg.rs | 0 | 11 |
| free_s3_lifecycle_pg/perf_static_import_batch.rs | 6 | 0 |
| free_s3_lifecycle_pg/perf_static_reservations.rs | 9 | 0 |
| ordinary_deletion_pg/d001_archive_publication_lock.rs | 0 | 2 |
| paid_storage_pg.rs | 0 | 7 |
| postgres_catalog.rs | 2 | 0 |
| scheduled_release_pg.rs | 0 | 7 |
| Total | 21 | 88 |

## Strengthened test oracles

- Public catalogue restriction: assert freshly inserted book IDs are
  positive and convert explicitly before public lookups. A malformed
  fixture must not turn a restricted-book denial into a false positive
  from looking up an unrelated/unrepresentable ID.
- D001 admission and delivery: convert exact body length once with a
  checked BIGINT conversion. Preserve all existing lock and denial
  assertions; incorrect fixture metadata must fail immediately.
- Max batch and reservation tests: check the chapter limit's SQL
  representation, use an i32 range for fixture chapter numbers, widen
  checked counts for BIGINT and check expected reservation indices,
  UTF-16 block counts/lengths and source sizes. Keep current 500-member
  test, assertions and SQL unchanged for valid values.

No production source changes. No reduced assertions, skipped tests,
schema change, dependency, or lint suppression.

## Retained positions

Retained casts are scoped to this baseline's fixture usage, not proof
of safety for arbitrary future inputs. Most are positive IDs from
freshly created database records passed into positive-ID request
constructors. Slot command key fixtures pack positive book IDs and
small chapter numbers into u128 (32-bit low field); the slot count
is a fixed two-entry array. Revision key bytes use small fixed
revision loops. The display-order test has ranges 1..500 and
501..100000. Other retained positions use short synthetic text,
fixed object lengths, a seven-edition fixture with 10-byte offsets,
or small explicitly enumerated chapter arrays. No reason to rewrite
those fixtures merely to reduce the advisory warning count.
Existing tests also cover invalid IDs and malformed values through
their intended validation paths.

## Cumulative Books and acceptance

All 207 baseline Books positions classified: 110 prepared corrections
(89 source and 21 separate test diagnostics), 88 retained, and nine
direct-stage coordinates deferred due to overlap with #1659.
Previous slices are #1669, #1671 and #1675. Counts refer to baseline
diagnostic coordinates, not proven defects or measured lint reductions.
Require Integration CI, Repository rules and relevant catalogue/import/
retention regression. Re-run combined modernization audit after
integration; no merge or deployment in this slice.
