# PERF-STATIC-06 / B / S023 / S349 — SINGLE import finalization

Source: PERF-STATIC advisory #1440. The previous SINGLE finalizer executed
seven statements per chapter (exact reservation/receipt check, chapter,
version, shape, object, publication, visibility update). A bounded 500-item
batch thus required 3,500 client statements in this section.

Verify every exact receipt using one ordered query over version IDs, with
unchanged actor, book, command, digest, content hash, size and bucket checks.
Reject mismatches before writing. Reservation and upload rows are immutable
by existing PG triggers. Use only those validated IDs for six set-based
materialization statements in dependency order; require the full row count
at every stage. Keep the existing transaction, book and job locks, lease
and replay checks, final visibility update and database guards.

Expected statement count in the changed section: 7*N -> 7. The unchanged
book/job checks, duplicate detection, batch tombstone, transaction boundary,
preparation, checkpoint writes, S3 traffic and direct PACK path are not
included. No latency or CPU improvement is claimed until measured.

Acceptance: the existing PG18 free_s3_lifecycle_pg suite now includes 500
synthetic immutable receipts, missing last receipt, swapped sources, wrong
bucket, bad digest, full canonical publication/shape/object joins, draft
book, job success and replay. Existing stale epoch/cancel and S3 tests remain.
Synthetic metadata exercises the B boundary only; MinIO acceptance is
separate. No new migrations, runtime flags, dependencies or S3 changes.
