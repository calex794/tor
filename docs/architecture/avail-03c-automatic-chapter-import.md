# AVAIL-03c — automatic queued chapter import

S023 continues to execute only durable owner-approved imports of canonical
UTF-8 files. The worker and its queue HTTP routes share one resolved readiness
decision. Existing owner/session/CSRF checks, holds, fingerprint validation,
legacy 700,000-byte source bound, lease epochs, verified S3 writes and atomic
publication remain. S023 IMPORT-30MB removes the separate 500-chapter batch
cap; large logical batches may use SINGLE when they do not fit the existing
physical PACK envelope. No remote URL/crawler is introduced. The canonical owner import page uses a local TXT preview (30,000,000
source bytes) and sends only the selected structured records after explicit
confirmation. MD, ZIP and DOCX remain available via the same owner route
with `?view=legacy`, using their previous limits and validation. Direct TXT
file selection in that legacy UI is rejected; old bounded HTTP contracts
remain compatible, including text extracted from archives. The prior
`?view=local` URL remains an alias. Page and worker asset versions advance
together so a cached legacy script cannot take over the default TXT page.

The local editor is available without an enabled queue; confirmation is
disabled when the queue route is absent. There is deliberately no fallback
that sends the complete TXT to an older writer. This makes private staging
and queue readiness a prerequisite for saving through the new TXT UI.
Unfinished local manual edits or approvals block the archive UI on the same
browser until explicitly reset/cancelled or completed. Queue admission and
the final transaction independently enforce authorization and reviewed TOC
identity; the client journal is not a security boundary.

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
