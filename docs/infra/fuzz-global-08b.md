# GLOBAL-08B — early import preview DB admission

The instrumented H-09 test in #1756, run 49101225978, job
151039687588, source checkout 1a40af80760e76e5c10619dd942c306b12d97d27,
reported 7 successful previews, 11 HTTP 503 and no HTTP 429.
All eleven diagnostics identified the live session DB stage, with
318–787 ms recorded in the handler. PgAccounts::session_actor has a
300 ms overall budget, including pool acquisition. The exact split
between SQL work and pool wait has not been measured. The CPU queue
was entered only after session, ownership and publication checks.

Limit the preview DB phase to two in-flight requests per author router.
Check origin, CSRF and presence of a validly formed session cookie before
admission. If both slots are occupied, return the existing private 429
response without a DB request. A syntactically valid but inactive session
can therefore receive 429 during saturation; never grant access on that
basis. Admitted requests still validate the live session, ownership,
publication state and append boundary. Release the semaphore before CPU
work, and on every earlier return/cancellation by RAII. Keep the existing
CPU active/in-flight limits, confirmation/idempotency logic, account
timeouts, pool size, and genuinely unavailable DB/CPU 503 responses.

Two is a deliberately conservative starting limit, not a measured
production capacity. The existing per-request JSON size limit is unchanged;
this is not a general request-body or per-user rate limiter. No persistent
state, caching, credentials, deployment or relaxed test assertions.

The isolated three-connection, 18-request H-09 regression keeps all
previous deadlines, liveness probes, status assertions and no-write check.
Retain existing static diagnostic evidence and strengthen the 429 contract,
missing-session guard and recovery after pressure. The branch name selects
existing instrumented runtime CI. Acceptance requires the complete test
with no unexpected 503; verify ordinary and instrumented behavior and
report success/rejection counts rather than assuming a throughput gain.
