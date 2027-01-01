# AVAIL-03c — automatic queued chapter import

S023 continues to execute only durable owner-approved imports of canonical
UTF-8 files. The worker and its queue HTTP routes share one resolved readiness
decision. Existing owner/session/CSRF checks, holds, fingerprint validation,
legacy 700,000-byte source bound, lease epochs, verified S3 writes and atomic
publication remain. S023 IMPORT-30MB removes the separate 500-chapter batch
cap; large logical batches may use SINGLE when they do not fit the existing
physical PACK envelope. No remote URL/crawler is introduced. The local TXT
preview does not upload the source; structured confirmation is a separate
implementation step.

| Setting | Dependencies | Schema | Outcome |
| --- | --- | --- | --- |
| absent | authenticated PG + private staging + destination | ready | run and mount queue routes |
| absent | any dependency missing | n/a | do not start or mount |
| absent | configured | unavailable | skip with warning; restart after repair |
| 0 | any | n/a | stop queue worker and routes |
| 1 | configured | ready | run |
| 1 | missing dependency or unavailable schema | n/a | fail startup |
| malformed | any | n/a | fail startup |

A build with s3-free requires the existing FREE publisher as destination;
the legacy non-s3-free path retains its existing repository publication
semantics. No new PostgreSQL plaintext fallback is introduced in the full
S3 build. Explicit PACK-direct still needs its separate reader/worker/storage
gates and requires schema readiness even when the queue mode is automatic.
Default transport remains SINGLE; previously pinned PACK jobs follow existing
recovery policy. Configuration presence is not proof of provider access.
No credentials, storage cutovers or VPS changes in this PR. S023 uses an
additive migration to remove the obsolete logical batch-count checks.

Acceptance: 32 runtime combinations, missing schema outcomes, real PostgreSQL
queue probe in the existing owner/cancel/worker test, real production-profile
startup with an isolated empty PostgreSQL queue and MinIO; assert explicit stop
omits the worker and routes, absent flag starts worker and anonymous status
request is rejected. Existing whole-worker PG/MinIO tests remain mandatory.
Require actual exact-head CI before merge.
