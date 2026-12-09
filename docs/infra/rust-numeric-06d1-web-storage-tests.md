# RUST-NUMERIC-06D1 / S023, S025, G-09, D001, S062: Web storage test oracles

Original Production audit run 48298878880 / artifact 16282826115.
Integrated base 3dfcc3286aff7dceb27e0e598581b81f56c96d2a.
Repeated three-profile advisory audit #1685 run 48370451830 passed 4/4;
Production artifact 16317387639 has 706 numeric diagnostic coordinates.
All 191 separate Web test/benchmark/example positions have the same
path and lint-code multiplicities as the original audit, across 63
files. This first test slice classifies 102 positions in 24 files.

| Path under crates/web/tests | Prepared | Retained |
| --- | ---: | ---: |
| chapter_import_queue_http_pg.rs | 2 | 2 |
| chapter_import_worker_contention_pg.rs | 3 | 4 |
| chapter_import_worker_contention_pg/single_reader_contention.rs | 0 | 2 |
| cover_s3_pg.rs | 4 | 3 |
| cover_s3_pg/private_cleanup.rs | 4 | 0 |
| cover_s3_pg/source_cleanup.rs | 2 | 1 |
| cover_worker_pg.rs | 2 | 8 |
| drop_04a_pack_direct_pg_minio.rs | 8 | 0 |
| drop_04a_pack_direct_pg_minio/retained_layer_pack.rs | 1 | 0 |
| drop_04a_pack_direct_pg_minio/v1_v2_transport.rs | 2 | 0 |
| drop_04d_worker_pg_minio.rs | 4 | 1 |
| drop_04d_worker_pg_minio/catalog_formats.rs | 1 | 0 |
| drop_04d_worker_pg_minio/catalog_import.rs | 3 | 5 |
| drop_04d_worker_pg_minio/guest_prefix.rs | 3 | 0 |
| drop_04d_worker_pg_minio/public_append.rs | 0 | 1 |
| drop_04d_worker_pg_minio/seo_catalog_load.rs | 0 | 1 |
| drop_04d_worker_pg_minio/seo_restricted_matrix.rs | 4 | 2 |
| drop_04d_worker_pg_minio/support.rs | 3 | 0 |
| drop_r4b1_pg_minio.rs | 4 | 6 |
| drop_r4b1_pg_minio/perf_mixed_cpu.rs | 1 | 4 |
| fnd05_restored_cover_pg_s3.rs | 0 | 3 |
| free_author_s3_pg.rs | 0 | 4 |
| free_author_s3_pg/d001_single_compaction_drill.rs | 0 | 3 |
| free_inventory_operator_pg_minio.rs | 1 | 0 |
| Total | 52 | 50 |

Check metadata in both in-memory import stores rather than allowing
a signed length to truncate on a 32-bit target. New non-network test
covers one valid byte, negative/zero sizes, mismatch, 2^32+1 and i64::MAX
with identical SHA. Check mock cover lengths and verified database
variant lengths before bounded GET. Exact metadata assertions fail if
a fixture is no longer representable rather than narrowing it.
The independently generated seekable PACK now checks compressed/raw
sizes, table bytes plus footer and frame count before serialization.
Preserve existing manifest and binary format, assertions, retention,
lease and real PostgreSQL/MinIO scenarios. The synthetic stores remain
test doubles, not proof of actual provider behavior.

Strengthen load and import expectations, chapter reservation claims,
UTF-16 coordinates and the restricted SEO matrix by checking exact
counts and ID conversions. Keep the 100000-chapter load exercise and
its existing admitted range. Convert elapsed microseconds and Unix
seconds without unchecked narrowing. No change to measured workload
or production algorithm.

Retained positions use current small fixture text/PNG lengths, small
fixed chapter/index ranges, positive database-generated book/chapter
IDs passed into success-path authoring requests, or bounded test
image components (120x190 or modulo 256). The CPU-ticks f64 conversion
is approximate benchmark reporting; retain the existing precision.
These rationales are specific to the current fixtures and do not imply
arbitrary future sizes/IDs are safe. The remaining 89 test positions
(39 paths, including one example) still require review.

No production code, SQL, schema, API, dependency, lint gate, skip or
deploy changes. Require Repository rules and Integration CI, including
existing PG/S3, reader, import and load regression. Tests and rustfmt
not run locally. Counts refer to original diagnostic coordinates.
Original global progress: 532/931 classified; 288 prepared corrections
(202 already merged at the initial checkpoint, 86 in pending packages),
244 retained, 399 not yet classified. A combined audit is needed for
actual new reduction.
