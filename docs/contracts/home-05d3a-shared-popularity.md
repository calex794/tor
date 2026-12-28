# HOME-05D3A — shared daily popularity refresh and live hydration

Construct one DayPopularityCache per application. Its clones share a single
process-local reservation, never a per-reader cache. A cold request returns
an empty optional shelf and reserves a read-only refresh. Concurrent requests
do not launch a new refresh for 60 seconds; the aggregate read has the existing
2-second deadline. Keep snapshots for at most 120 seconds from publication.
A failed refresh clears its snapshot; an older reservation cannot replace a
newer one. Lock contention returns no snapshot; no lock is held across await.
This is request-triggered background preparation, not a periodic site-wide job.

Only book IDs and aggregate counts are shared. Hydrate at most 512 ranked IDs
with one current database query, using the existing live public/basic gates,
current free publication and session-derived Hide/theme/owner exclusions.
Apply filters before the final limit (1–24); preserve the supplied rank.
Reject duplicates, zero and nonrepresentable IDs. Revoked sessions fall back
to guest public/basic visibility as in the other lower shelves. The 200ms
client deadline bounds pool acquisition and the hydration wait; it is not a
measured SLA or an added server-side SQL timeout. On error, the HTTP consumer
must omit the optional shelf rather than fail the homepage.

A book with a valid current publication can retain a slightly outdated count
until refresh; a held/deleted/ineligible book cannot be returned. No account
IDs, new tracking, campaign weights, metadata cache, migration or write path.

This slice is the reusable backend for the day top, not a public rendering
change. Wire one cache into the existing application state, use a separate
opt-in day shelf, and preserve the home-order UI, current cover and CSP
authority. The low-exposure shelf requires its own relevant candidate
selection and confirmed evidence; do not reuse popularity as that signal.
Exact-head CI, EXPLAIN and large-catalogue timing remain mandatory.
