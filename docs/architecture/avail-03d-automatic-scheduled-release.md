# AVAIL-03d — ready scheduled release worker

The existing S058 bounded loop starts automatically in authenticated PostgreSQL
when its read-only chapter and book cadence schema probes pass. The full S3
build additionally requires the configured FREE publisher for automatic mode.
Explicit 0 stops; explicit 1 retains the legacy strict authenticated PG/schema
requirements. Missing schema in auto mode warns and skips; restart after repair.
No worker runs in demo or AUTH=0. Existing interval, batch bounds, schedule ACL,
version, hold, time gate, lease, event and cursor fences are retained.

A paid cadence is never implied by automatic S058. The runtime supplies a
paid capability only after both its separate grants and author publisher have
been constructed successfully. This includes configured private store/keyring;
it is not live provider health evidence. Existing explicit S058 activation
also obeys this paid boundary. Scope filters the exact first invisible chapter
before claiming a book; it does not jump to a later free chapter. Binding and
final release recheck the paid scope in their locked transactions. A race
rolls back without terminal state, publication or cursor advance; the existing
lease expires and recovery can resume when eligible. An already prepared
paid edition still needs the exact attached object and manifest checks.
Trusted low-level repository methods preserve compatibility for explicit
callers/tests; the HTTP runtime invokes only scoped worker methods.

No new paid checkout, storage write, paid grant, keyring activation, financial
admission, migration, or deployment is introduced. Existing verified FREE
staging and legacy repository semantics are unchanged. Author forms can still
save schedules when operators stop the worker; unified readiness diagnostics
remain a later AVAIL task.

Acceptance: pure startup combinations and schema outcomes; real PostgreSQL
paid fixture proves no claim, no binding and no final publication without
paid scope, then the same bound edition releases with scope enabled exactly
once. Production-profile smoke checks real automatic start with paid disabled,
explicit stop, and refuses retained schedules. Existing S058 and S3 worker
acceptance retained. Exact-head tests are required before merge.
