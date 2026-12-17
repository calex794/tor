# SCHEDULE-JITTER-01: bounded initial dispatch

Scope: automated S058 book cadence and DROP-U paid-to-free slots only.
Manual release, manual tariff commands and explicit chapter timestamps
remain exact-mode. No new worker, periodic task, external broker or
per-chapter sleep. Existing worker batch and lease limits stay intact.

## Contract

- Nominal time is the durable occurrence identity and Moscow cadence.
- A stable queue-domain/book hash yields 0..300 seconds, inclusive.
  All occurrences of a book within a queue share the offset; close or
  duplicate times cannot reorder chapters or accumulate drift. Domains
  are independent so the two workers do not systematically align.
- PostgreSQL stores a generated dispatch_at, indexed for initial due
  selection. DROP-U retains lease priority via COALESCE(lease,dispatch).
  S058 keeps its nominal cursor and occurrence/token fence. An already
  claimed job is never re-randomized; expired claims remain recoverable.
- Opt in at process startup with TOR_SCHEDULE_JITTER_ENABLED=1. Unset or
  any other value leaves existing exact-mode behavior; the separate
  DROP-U and S058 runtime readiness gates still apply. Use the same
  setting on every replica. Rollback by disabling and restarting; no
  published chapter or nominal schedule is undone.
- Admission is not a five-minute completion SLA. Poll cadence, service
  time, worker failures and accumulated backlog can add delay. Do not
  compensate by opening early or violating chapter order or caps.
- New generated columns and two additional indexes affect only schedule
  tables, not all books or chapter bodies. STORED columns rewrite their
  tables; assess size, lock time, and backup/migration readiness before
  production rollout. Existing migrations remain frozen.

## Acceptance

Disposable PG: 10,000 synthetic book IDs per domain, all 301 second
buckets, peak 15-second bin, independent domain collisions; precise
DROP-U admission and expiry with two competing claimers; S058 no early
publication, two ordered chapters, next nominal cursor and stable offset.
Existing exact-mode tests still run. Test markers are
SCHEDULE_JITTER_DISTRIBUTION_OK, SCHEDULE_JITTER_DROP_U_OK and
SCHEDULE_JITTER_S058_OK. No timings claimed until real CI completes.

Next: opt-in real managed-process joint S058/DROP-U reader load with
arrival histogram, queue age, completion lag and separate resources,
then decide if any concurrency/rate adjustment is needed.
