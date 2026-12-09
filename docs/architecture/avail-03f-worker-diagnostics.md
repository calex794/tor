# AVAIL-03f — local worker readiness and queue evidence

The already authenticated, no-store /ops/overview renders startup decisions
for the five AVAIL worker families. Decisions are recorded by the actual
entry point after preparation, not inferred from queue emptiness. Explicit
stop, missing prerequisites, failed readiness, ready and local task start are
distinct. Embedded/test routers without startup evidence show unknown.

Moderation, import, scheduled release and verified guest-prefix runners
record bounded numeric cycle outcomes, last completed cycle, last cycle
without technical error and last cycle with actual processing progress. Idle, progress, retry, failure and timeout are
distinct. Progress is a completed processing step, not a count of successful
publications; a schedule tick may settle stale/blocked work. Covers retain the
existing richer local heartbeat and queue diagnostics. No claim about another
replica, live S3 access, or exactly-once completion is made. Cancellation does
not synthesize a receipt. A stale cycle and three consecutive errors warn.

The existing operator-only inspection uses the same pool and concurrent
950ms budgets. Owner repositories expose only capped counts (1001+ is a
lower bound) of unresolved moderation observations, active import jobs,
manual release jobs and due book schedules, and unsettled exact guest-prefix
events. No task payload, user identifiers, provider credentials, raw errors,
SQL text or private URLs are rendered. Missing measurements stay unknown.
Queries have bounded returned rows and a timeout; no new DB index or migration.
No new route, permissions, workers, payment flags, deployment, or dependency.

Acceptance: startup-state/actual-cycle tests, capped count/unknown rendering
test, existing operator auth/no-store tests, real S059 Chromium assertions
for the five rows and explicit cover stop, and exact-head Integration CI.
A later load test must quantify additional overview query cost and exercise
real worker metrics through a production-shaped process. PERF-02c remains a
separate integration blocker; no query threshold is changed in this slice.

AUTH-READ: the existing local runtime recorder also covers the sixth family,
chapter SEO preparation. The entry point records its explicit default-off
configuration and completed readiness; the actual runner records start,
each bounded sweep attempt and any due expiry cleanup. A settled scan with
no due candidate is progress of the cursor, not a stored receipt or indexed
chapter. Lease loss and retry-next-sweep are retries; outer deadline and
cleanup deadline are timeouts, not successful idle cycles. Failed cleanup
cannot report a successful cycle. A stale cycle (90 seconds) or repeated
errors uses the existing warning logic. The operator overview shows no
chapter identity, generation, credentials or provider details, and runs no
additional diagnostic SQL. These local counters do not certify another
replica, live sitemap completeness or an external search engine's index.
The actual publication gate and runtime settings are unchanged.
