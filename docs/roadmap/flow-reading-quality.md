# FLOW duration by book and chapter · F-12 / S046 · #1960

This increment follows the coverage branch. Existing FLOW V3 receipts already
carry the immutable grant edition and the canonical 19-byte frame. Reading
requests keep their existing payloads and transaction. A normal closure sets
one pending bit on the existing parent row. A separate bounded step in the
existing worker reads only that closed session before the 72-hour TTL. The
session lock serializes projection, withdrawal and expiry. Summary writes and
clearing the bit commit together. There is no synchronous historic backfill.

For each completed 30-second UTC slot, take the common prefix of the observed
book, chapter and edition keys. The site receives the union. Two chapters of
one book contribute once to that book. Different books or missing edition
metadata leave the slot unresolved at site level. Engagement is ORed inside
the same visible slot. No active time is assigned to an individual book if
two books were visible. No seconds are inferred from a segment. Guest
renders are independent. Distinct logins and guest renders cannot be deduped
as people. Missing or inconsistent receipts do not yield a partial guess.

The duration report uses observation days, including the incomplete current
UTC day. The older session report and the processing check use closure
days. Sessions can remain open for up to 24 hours, with 30 minutes idle
expiry. A one-minute worker interval is not a one-minute end-to-end delay.
Lost or expired jobs leave the closure reconciliation incomplete. Before
migration, no duration is claimed. Empty readings are unknown, while a
measured zero active count stays zero.

## Operational bounds

- Up to 1,024 grants of 64 frames, 97 windows of 30 slots, one parent
  per projection. Existing parent deletion remains authoritative.
  Round-robin projection, expiry and refresh when all are due. Advance
  past a timed-out parent in memory and revisit skipped rows within the
  next sweep or on restart. A failed projection leaves its durable bit set.
- Only nonempty keys. At most four levels per observed slot, one row per
  grain, key and guest class. Hourly history covers 168 hours, daily history
  covers 180 calendar days. Each sweep deletes at most 256 of each.
- A keyed book refresh coalesces writes. Up to 128 books refresh per batch,
  1/7/30/90 days and equal previous intervals. Midnight advances pending
  keys. An old window is excluded until refreshed. The previous period is
  displayed separately. No inferred growth from absent evidence.
- The admin pages and new projection share a single immediate permit.
  Login and role checks are live, with separate admission for one
  authorization at a time and at most 20 waiting for up to 50ms. Only the four site session summaries are
  cached, 60s fresh, up to 300s explicitly stale. No cached title or ACL.
  Browser GETs cannot trigger a recalculation. The main overview executes
  its existing adapters sequentially under its original 950ms deadline.
- The public catalogue and book links use current eligibility and keyset
  pages of 20. Chapter rows sum at most two periods per returned chapter.
  Previously measured time of hidden titles is only part of the site total.
  The new list is restricted to public basic books as in the existing
  discovery report. Admin time data confers no reading rights.

## Verification and release

Run the attribution unit tests, installed exposure_pg and audience_http_pg
tests under the existing disposable setup. The HTTP test locks the daily
table, reads a warm period, races 20 cold requests with the public catalog,
checks server-side cancellation and revocation, then verifies recovery.
Also verify the browser, mixed loads, RSS, WAL and queue
age before acceptance. The independent PG fixture covers cross-book
overlap, same-book chapters, replay, locked parent, restart, guest totals
and admin hold. No new HOME ranking, author rights or commercial attribution
is activated by this increment. Deployment is separate.
