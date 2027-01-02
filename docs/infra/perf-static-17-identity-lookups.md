# PERF-STATIC-17 — batch bounded identity lookups

A-06/S004, E-03/S012 and HOME-05B1 explicit reader preferences. Base f32de21fcbddf0cde0f823dd81e343ce92f3ed6e.
No migration, routing, public numeric lookup, UI or preference limit changes.

- Standalone PgMentions::verified_candidates: one array/ordinality statement
  instead of up to 100 individual queries; invalid-only and empty input
  perform none. Same first-100-token bound (including invalid input),
  duplicate order, exact handle namespace, visible comment and public book
  checks. The main public-book comment write already batches its lookup and
  insertion; it is deliberately unchanged. No claim that this standalone
  helper is on that hot write path.
- Account profile repository: common live public-handle and address
  predicates for single and batch lookups. Bulk handle lookup retains input
  order, case folding, validation, active-account check and absence.
  Saved-ID labels retain handle preference and private-email name filtering.
  Both batches bound at 200; recommendation form retains its 16-entry limit.
- Recommendation form: up to 16 handle queries -> at most one (current
  preferences read and save are separate). Existing id: choices must belong
  to the actor's current row. A missing handle rejects all changes. Owner
  labels: up to 16 queries -> at most one under existing 150ms deadline;
  a database failure omits the optional label batch rather than partially
  presenting results. CSRF, live session, revision CAS and saved numeric IDs
  remain unchanged.

PG tests: first-100 input, duplicates, unknown, hidden participant and
missing book in existing E-03 fixture; account batch ordering, case, invalid,
suspended, bounds and label fallback; HTTP preference form mixed id/handles,
duplicate resolution, unknown handle atomic rejection, omission and clearing.
Existing real browser and integration regressions required.

These are static client statement count bounds, not measured latency.
The main comment write is not accelerated by this change.
