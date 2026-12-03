# PERF-STATIC-09 / DROP-R4b1/R4c — PACK admission batching

The active planner schedules a frozen descriptor with one exact source
SELECT and one membership INSERT per approved frame. Validate bounded
frame structure in Rust, then use an ordered parameterized inventory
SELECT over chapter/version pairs; compare every returned identity,
digest and size, retaining existing book/FREE/moderation checks.
After the same job and immutable specification inserts, insert all
membership in one statement and require the exact affected-row count.

The original transaction, unique live-book admission, fingerprint replay,
immutable membership guards, lease and later B/G verification remain.
There is no new publication/entitlement, S3 operation, schema or runtime
flag. A missing, held, mismatched or duplicated frame fails closed.

Changed fresh-path SQL count is 2*N -> 2 (128 -> 2 for 64 frames).
On replay the validation is still performed (N -> 1); the existing
membership is reused. Other fixed queries and transaction overhead are
excluded. These are structural counts, not measured CPU/time.

The existing disposable PostgreSQL18 free_s3_lifecycle_pg suite exercises
64 real SINGLE metadata records, reverse-order descriptor, invalid final
hash/pair, duplicate, hold, wrong owner, empty queue after rejection,
exact immutable membership and replay. The synthetic descriptor proves
admission only; independent real S3 verification remains mandatory.
