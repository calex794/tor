# AVAIL-03e — automatic guest-prefix preparation

The existing AUTH-READ verified preparation runner is automatic when the
authenticated PostgreSQL runtime has compiled s3-free, its existing private
FREE publisher and a ready preparation schema. Explicit 0 stops. Explicit 1
requires dependencies and fails startup if unavailable. Automatic mode skips
with a warning and requires restart after repair. Invalid settings fail closed.

The read-only readiness probe checks the persistent sweep singleton, cursor,
policy revision, exact derivative and queue columns, including terminal
projection status and the enabled exact-source/immutable-derivative database
triggers. It does not claim jobs, migrate, read source bodies or contact S3.
The configured publisher is not proof of live provider health. No second
SDK configuration, credentials or database pool. Start after listener bind
and retain the existing shutdown registration.

Existing bounded catalog discovery (32 books per page and existing chapter
page bound), one source attempt per process, 30-second consumer budget,
10-second sweep budget, global cursor lease, retry/backoff, exact edition
hash, eligibility and post-I/O authorization checks are unchanged.
The worker does not change a book's reading policy or enable new reader
routes, expose full text, admit paid editions, change prices, or produce
public storage URLs. The reader rollout fence remains independent.

Acceptance: 16 runtime combinations, missing provider/schema handling,
read-only probe on the existing real PG checkpoint fixture, and full
production-profile process startup/explicit-stop check on disposable
PG/MinIO with a before/after digest of book policy identities and revisions.
Existing exact-version, stale lease, SINGLE/PACK and no-fallback tests remain
required. No deployment or CI success claim.

This slice is stacked on AVAIL-03d to preserve the running earlier CI.
