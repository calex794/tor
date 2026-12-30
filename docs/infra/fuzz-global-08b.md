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

## Follow-up — admission before JSON decoding

The first bounded DB admission candidate (ade900de, integration run
49450582144, reading job 152223430775) still failed H-09: 1 successful
preview, 15 HTTP 429 and 2 HTTP 503; both remaining failures were live
session lookups (302/310 ms logged). Admission occurred after the large
JSON extractor, so excess requests still performed decoding on the two
Tokio workers. This does not isolate pool wait from runtime scheduling.

Move the same two-slot gate before the JSON extractor, rejecting foreign
Origin first. Admitted requests retain the exact 2 MiB router body limit,
JSON validation, mandatory Origin/CSRF, session and owner checks. A 10s
body collection deadline bounds slow-upload retention of a slot; timeout
returns private 408. During saturation, a same-origin request may receive
429 before body/CSRF/session validation, without granting authority or
access. Genuine DB and CPU unavailability remain 503. Keep the 300ms
session deadline, three-connection pool, CPU executor, and existing H-09
status/latency/pressure assertions. Add a no-DB negative control proving
saturation precedes JSON decoding and foreign-Origin rejection remains.
The 10s upload deadline is provisional, not measured production policy.
Require exact-head functional CI before claiming the issue is resolved.

## GLOBAL-08C — independent review and fixture fidelity

Preserve the concurrent pre-JSON admission follow-up from 68b68911 on
main 29bd3390. Factor its admission/Origin/JSON stage into a DB-independent
helper. The previous offline negative control tried to construct a sqlx
pool from tor-web, which has no direct sqlx dependency. The revised test
exercises the very same helper as the HTTP route with no DB and verifies
foreign-Origin denial, saturation before decoding, malformed-JSON
rejection, and permit release on both failure and success. No dependency
or lockfile changes. Keep the existing provisional 10-second body
deadline, 2 MiB router limit, two admission slots and 300 ms session budget.

Prepare the two unchanged large JSON wire payloads before the H-09
start barrier, rather than performing client serialization on the same
two Tokio workers that execute the server. All 18 real route requests,
payloads, background pool pressure, liveness probes, server-side JSON
decoding, ZIP/TXT processing and original acceptance assertions remain.
This improves the in-process fixture's fidelity to remote HTTP clients;
it does not establish a throughput gain or prove the prior root cause.
Current main also changes account transaction setup to fewer round
trips; comparisons with earlier checkouts are not paired experiments.
Require exact-head instrumented acceptance before merge.

## GLOBAL-08F — paired H-09 test after #1768

Use the same pre-encoded TXT and ZIP inputs in both coverage builds.
#1756 now uses the main handler. #1824 holds the two-permit candidate.
The earlier stacked candidate in #1756 is historical. Keep the two branches
separate during measurement. Shared Git ancestry alone does not tell
which handler is active. Check the source files against main.

Run three bursts of 18 requests on one router and PostgreSQL pool.
Each burst retains its own pressure task, health and readiness probes,
deadlines, response assertions and follow-up preview with no writes.
Report the slowest successful preview separately from all-response P95
(which includes 429), and record recovery after each burst. A failed
round fails the test. The follow-up requests are outside the 54 requests.
CI runners vary, so use this comparison for rejection counts and
recovery under this fixture, not a production capacity estimate.
