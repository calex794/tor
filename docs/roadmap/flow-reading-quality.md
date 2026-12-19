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
  displayed separately. Preserve previous-only rows until both comparison
  windows have expired; current counts remain NULL and never enter the
  positive-time ranking. No inferred growth or decline from absent evidence.
- The admin pages and new projection share a single immediate permit.
  Login and role checks are live, with separate admission for one
  authorization at a time and at most 20 waiting for up to 50ms. Only the four site session summaries are
  cached, 60s fresh, up to 300s explicitly stale. No cached title or ACL.
  Browser GETs cannot trigger a recalculation. The main overview executes
  its existing adapters sequentially under its original 950ms deadline.
  New duration reports retain the existing 750ms statement and 75ms lock
  limits and add a local 850ms transaction timeout. Both projection and
  duration queries disable parallel PG query workers and use 2MB work_mem.
  These are per-operation limits, not a hard bound on whole-process memory;
  mixed resource and cancellation acceptance is still required.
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

## Scoped comparison on the administrator's own interests

The explicit books view `view=quality` reads up to 20 currently eligible
catalogue IDs. The existing C query uses book + time and account + book
indexes to verify retained proofs. Its denominators count first retained
verified completions per account and book in a fully mature UTC interval.
D7 and D30 have distinct entrant intervals. The numerator requires a new
chapter completion in that book on the exact follow-up day. This is not a
claim of first-ever reading, whole-book completion, or an eligible next
chapter being available to every entrant. D1 is not inferred.

On a miss this diagnostic reads keyed C evidence and the existing scoped
organic 24h FLOW observations sequentially under the report budget. Up to
four aggregate pages (80 books), 60s maximum age. Live catalogue IDs,
administrator role, reader interests and exclusions are checked again.
Only the aggregate evidence can be reused. No refresh of global HOME
indexes or raw reading data is initiated. No caller-supplied actor or
profile, personal cache or per-user history.

Compare the accepted discovery selector on this bounded ID-ordered scope,
not a replay of the full 512-book rotating shelf. Both orders share the
same verified interest scores, live restrictions, free publication check
and top 12. A single adjacent swap requires equal relevance and at least
20 entrants on each side for both horizons, with at least 10 percentage
points advantage in each. These are provisional diagnostic cutoffs, not
a statistical significance test. Missing evidence preserves positions.
Visible time, clicks, sales and raw counts cannot lift a title. No effect
on live ranking. Held-out outcome evidence is still required.

## Unified catalogue page

The current public BASIC/general catalogue now supports keyset views by ID or positive observed duration in either direction, explicit current/previous-only/unknown time filters, bounded title/author word search, book and owner IDs, genre and tag. Unknown rows do not enter the positive-time rank. Filters and cursor persist in navigation. Current metadata eligibility remains mandatory. All filtered report queries use the same local transaction and statement limits; rare or expensive combinations may return unavailable rather than scan without a deadline. Filtered global totals are not inferred from one page; the displayed site totals remain explicitly site-wide.

Each book page enriches at most 20 live IDs with the existing qualified organic HOME 24-hour snapshot and C-owned closed-hour starts/completions. The selected reading-time window is still calendar UTC days; source windows are labeled separately. Four aggregate pages can be cached for 60 seconds; no titles, ACL or individual history is cached. Source misses are sequential under the original 950ms HTTP deadline and shared report permit; failed sources show unknown values rather than trigger retry. C evidence has a local 850ms transaction limit and 2MB work_mem. No new history, per-user identity, schema, global recomputation or extra collector. Full-table summary counts, ranking beyond positive duration and chapter cohort continuation remain to be completed. Exact-head tests pending.

## Site catalogue snapshot

The overview and catalogue page read at most one of four numeric snapshots. The same background worker rotates all four periods with projection, expiry and refresh. Each snapshot uses one statement, the existing exact public BASIC catalogue counter, keyed classification exclusions and already materialized period rows. Never enumerate all books. The sparse measured and classification scans are independently capped at 4,097 rows, including one sentinel; over 4,096 makes the corresponding count unknown, not an extrapolation. Snapshot membership is live at capture, and its totals are site-wide, not filtered-page totals. Missing current measurement is not proof of no reader. Pending and freshness remain explicit. Site duration is from finalized sessions, including noncatalogue and ambiguous time; do not divide it by catalogue counts. No title or identity is persisted. Reads accept only the current UTC boundary and a maximum five-minute age, no HTTP-triggered regeneration. Background queries retain the 150ms statement/200ms transaction bounds, the shared immediate permit and pool-idle gate. Four extra indexed reads per refresh cycle, no second worker or changes to online reader transactions. The cap deliberately prioritizes availability of the site over exact global totals at high active catalogue size; if production needs beyond this cap, add an incremental count projection based on measured keys, not a synchronous catalogue scan.

## Production ranking input — bounded organic lottery

The existing mixed HOME strip allocator can now consume a separate positive organic readership hint from the same process-local serving cache as campaign pacing. This is not a new recommendation engine, per-reader profile, or new production flag. The existing ranked/SQL candidate paths and the single allocator remain authoritative. The hint cannot insert a candidate; live eligibility, explicit exclusions, interest scores, source ceilings, owner feasibility, unique books and promotion spacing are unchanged. Campaign weights are unchanged; relative selection odds can change because a qualified organic candidate has weight 2 instead of 1. New, sparse, unknown and all other organic candidates retain weight 1. This is a conservative positive popularity/continuation heuristic, not a measured improvement in reading outcomes.

The existing once-per-minute detached refresh checks spare pool capacity (at least two idle connections), takes the shared immediate analytics permit and spends at most 200ms on the additional signal. It reads no more than 50 indexed positive 7-day period keys; at most 20 currently eligible, non-dirty books qualify with a conservative lower bound of 60 registered active 30-second slots (active minus all guest-visible slots). C then checks the identical retained, verified completion cohorts for D7/D30, using a fixed 30-day mature enrollment window, at most 20 IDs, 100ms statement/120ms transaction budget and no parallel workers. Both horizons require at least 20 eligible account-book pairs and at least 10% verified same-book return on the corresponding day. These thresholds and 2:1 odds are initial policy choices, not statistical significance or proof of quality. An unavailable or insufficient source yields neutral weights. The hint stores at most 20 book IDs, expires after 120 seconds or UTC midnight, and never grants access. No reader request waits for the refresh or issues an additional ranking query. The original D7/D30 adjacent-order comparison remains diagnostic; the serving hint is deliberately narrower and uses prepared book-period evidence as well. Actual live uplift cannot be established before production observations.

Acceptance includes positive/unknown/stale/dirty/moderated candidate checks, C sample qualification, existing mixed source and owner constraints with a live exclusion, and unchanged neutral behavior. All previous integration and mixed-load gates remain mandatory. No deployment is included.
