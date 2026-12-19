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
- After the successful joint opt-in runtime proof on e6845f41, make
  jitter the ordinary managed-worker behavior for both queues. No
  separate runtime setting is required or admitted by the VPS guard.
  The existing DROP-U and S058 readiness and emergency-stop gates remain.
  Direct exact-mode repository witnesses remain available to test the
  nominal occurrence and recovery contracts. Roll back via the normal
  versioned binary rollback, without undoing completed chapters.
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
SCHEDULE_JITTER_S058_OK. The earlier opt-in joint runtime proof (Integration CI run 50129116878)
reported 60,556 successful requests, offsets 186/228 seconds, 75/112
early-admission checks, and 64 chapters drained in 17,663 ms in the
separate scale witness. Re-run all gates on the synchronized release
candidate with automatic jitter; prior results are not exact-head proof.

The consolidated release branch also opts in to the managed-process
reader-load lane. The joint runtime witness starts both workers without
a jitter selector, prepares an unclaimed DROP-U slot and a pending S058
chapter with future dispatch times, and runs concurrent HTTP readers.
It checks both early-admission fences, exact completion receipts,
unchanged paid edition, the next nominal S058 cursor, and reader
progress. The distinct required marker is DROP_U_SCHEDULE_JITTER_RUNTIME_OK.
Existing resource and queue-drain witnesses remain required.
This is a bounded joint functional load witness, not a saturation SLA.
