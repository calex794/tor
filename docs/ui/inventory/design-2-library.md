# DESIGN 2 — D2-01, first slice

Source: approved TOR_reader_library_v10.html, original interactive prototype.
Main base: 51fc70a262fdefead9e9b85ff02166b48ed8b3c3. S007 / C-08 / H interface.

Existing saved shelf, explicit manual states, independent favorites,
all-book union, completion history, age authorization and keyset paging
are reused; no migration, SQL contract, purchase or access change.
Original V10: exposed the existing saved filters as native navigation links.
Decision 2027-01-01: sidebar links represent sections only. Rename the saved
section to "Сохранённые книги"; all five manual states and independent favorites
remain in its existing GET filter form, not in the sidebar. Direct filtered URLs
continue to work and select the saved section. Preserve the six section counters
and the archive parent highlight; do not change actor-local preferences, queries,
access rules, or the database. Keep one aria-current per navigation.
The approved prototype uses a list of recent visits; the current history
is factual first completions, not invented visits. Preserve that boundary.

All-book and history cards now use the same confirmed public cover helper
as the rest of the library, with the existing bounded/deduplicated cover
lookup. Ordinary/pending deletion never requests a public cover. History
links still target the book; do not manufacture a pinned paid reader URL.
Responsive rows reserve an explicit cover column and allow text to wrap.
No new SQL query type or storage dependency.

Acceptance: existing C08 disposable PG/HTTP fixture (including isolation,
live age and revoked session), unit tests for active navigation and cover
eligibility, existing reader-browser native GET path and 320/390/1440
navigation bounds. Pending exact-head CI and screenshot review.

Remaining D2-01: compare populated cards and all read models to prototype,
translator metadata and stable nickname geometry, progress and counters
from real facts, favorite and subscription controls, query selection cost
and exact history scope. Do not mark the entire package accepted.

## Card enrichment and existing follow action

Reused the same factual catalogue projection rules with a smaller library-only
batch: live session even for BASIC, explicit age grants, current publication
intersection, public owner membership and redacted public name/claimed handle,
F-05 work-rating arithmetic, actor completions and book follows. One bounded
read-only batch for the selected panel replaces the old shelf progress batch;
no description/body, no N+1, no schema migration. The existing base panel
queries have not yet been removed. Missing/failed metadata is omitted,
not synthetic progress or rating. Archived/pending/held rows do not gain
metadata or controls. Profile links use claimed handles only (legacy unclaimed
names stay text). A bounded creator row prevents long names displacing counts.
Saved shelf follow/unfollow uses the existing CSRF/Origin/actor-checked POSTs
and an optional fixed return-to-library flag, never a user-controlled URL.
No payment or entitlement change. State/favorite filters reset after follow.
Extended C08 HTTP and S020 actor-catalog PG tests; renderer unit coverage.
Exact-head compilation, browser geometry and PG acceptance remain pending.

## Cover controls, acquisition scope and query selection

Fixed the exact three Rustfmt differences from the previous CI. Saved
book artwork now has native heart and bell POST controls. The heart
changes only the private favorite bit; a stale cover form cannot overwrite
the manual reading state. The existing preference endpoint rejects mixed
or invalid fields and preserves the same live session and eligibility
checks. The bell uses existing authenticated follow actions. No new route
or script; no public reaction, payment or grant is changed. Pending and
ordinary deleted rows retain their private metadata and old preference
form but do not get the new overlay controls.

The acquisition panel uses the same canonical purchase projection with
the old exclusion of bookmarked books disabled. The older
purchased_only_books API retains its semantics. All, History and nonempty
Acquisitions now state the number of rows on the page, not an invented
total. Sidebar-wide totals are not yet implemented.

Explicit tabs load only their selected base panel, plus its bounded
metadata and cover batch. The default reading pane preserves the global
empty onboarding state by probing the saved, purchased and updates
panels only while all earlier results are empty. Purchase-link hydration
only runs for updates. No unused cover batch from hidden tabs.
The reading onboarding probes are not claimed to be zero-cost.

Added C08 tests for one-field favorites, CSRF, other-actor denial and
retention of the reading label; renderer tests for accessible overlay
controls. Exact-head compilation, browser/PG acceptance and actual
purchase-backed regression fixture remain pending. No VPS changes.

## Verification repair

The last candidate passed PERF-STATIC but the ordinary integration
preflight stopped on one rustfmt difference. The RIL guard also rejected
the shared preference update because it only recognized the former inline
SQL. Keep its ownership, live-session, age and CSRF proof requirements:
now require both exact actor-bound handler calls, both exact delegates
with distinct state-update flags, and the same SQL eligibility, digest and
bind checks in the shared mutation. Added negative tests for a wrong actor,
wrong delegated digest and overwrite of the existing reading state.
The route and policy registry are unchanged.

Added native Chromium clicks for both cover controls and preservation of
the reading state; extended the existing real paid/free ordinary-deletion
fixture to assert that a direct purchase remains visible in Acquisitions
before and after saving the book, and not for a stranger. These are new
assertions, not passed results. Await exact-head CI before further scope.

## Full acceptance follow-up

Integration 50896075043: 23/25 jobs passed. The reader-browser
job stopped at the old global-empty heading after bookmark removal;
the selected Saved panel intentionally uses its own empty heading.
The assertion now checks the actor-scoped bookmark API before and after,
POST 303, no remaining card, and the correct tab-specific empty state.
A unit test distinguishes the global and selected-panel empty states.
No runtime bookmark or authorization logic has been changed in this repair.
New exact-head acceptance is required.

Integration 50903762762 passed the new removal checks and reached resume.
The next failure was a non-exact Playwright locator: the sidebar 'Продолжить
чтение' and the card 'Продолжить' both matched. Scope both resume assertions
and clicks to the actual continue-reading panel and exact label. No runtime
or authorization change. New browser result pending.
