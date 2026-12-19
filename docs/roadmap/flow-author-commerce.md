# F-12 / S046 — AUTHOR + COMMERCE (#1961)

Stacked draft on QUALITY. Reuse the private existing book-statistics page and
its B-owned active membership rules; new /books/{id}/stats/reading tab is
linked from the author workspace. Inside the FLOW read transaction the
exact live session, active account and active owner/translator/moderator
membership are required. Held/deleted/pending-deletion books are excluded.
The final HTTP check repeats session and membership, no shared report
cache. No reader identity, text or entitlement is disclosed.

The new tab reads a single keyed period and at most twenty released
chapters, not a site summary or raw V3 frames. C-owned optional starts and
completions use closed-hour windows; D7/D30 use fixed 30-day mature
enrollment and minimum 20 account-book pairs for display. The clocks and
scope limits are explicit. Existing historical stats and CSV share the
same report admission and gain a read-only 850ms transaction deadline.
All new work uses the existing global one-permit admission, separate
bounded authorization, 950ms request deadline, shorter SQL transactions
(200ms FLOW/D, 120ms optional C) and no parallel query workers.

Direct finance is read from immutable finance_chapter_postings plus exact
refund and swap reversals. The two sale cohorts use posting dates and
current UTC partial day, with reversals attached to the original sale at
capture. This is not period cash flow. No legacy purchase without D
posting, Layer, payment/provider balance, or individual reader disclosure
is inferred. The author sees book turnover and only their own recipient
net accrual; administrator sees net platform and creator pool through
/odmen/audience/commerce?book_id=... and the catalogue links. No customer,
recipient identity, or per-purchase output. A new keyed finance index
supports at most 4,097 postings (sentinel included) across both periods;
above 4,096 the numbers are unknown. This is bounded exact drilldown,
not a new accounting ledger, and not yet a full-catalogue finance
projection. The ordinary index build needs deployment planning, never
performed from HTTP. No attributed conversion is claimed.

The existing D08 checkout/replay and D06 refund/swap PostgreSQL fixtures now
assert the new book report against the actual immutable postings, including
personal accrual, zero results for another recipient and the admin projection.
HTTP fixtures check book participant access, guest/foreign denial, hidden
and revoked authority, matching keyed duration and independent admin commerce.
These are added acceptance cases, not claims that exact-head CI passed.

Remaining package acceptance: exact-head CI, browser and sustained mixed
workload; add indexed incremental site-wide
commercial summary, Layer evidence and publication/continuation trends.
No production deployment.

## Site-wide direct sales projection

The optional D-owned daily sale-cohort projection stores no reader or recipient
identity. Three narrow AFTER INSERT work-key hooks run in the same canonical
posting transaction (one indexed key, no shared daily-counter lock). Installing
these triggers takes brief table locks and must be planned; their overhead and
failure coupling to checkout require acceptance before release. History uses a
migration-fenced ceiling per immutable source and 256-key batches. No keys are
removed until all three backfills finish, so replay and concurrent low-ID
commits cannot double count. Every aggregate update and key removal is one
transaction. A singleton lock serializes projectors across instances. The same
optional maintenance rotation and report permit keep work away from normal
traffic; HTTP reads at most 180 daily buckets and refuses incomplete results.
This covers direct purchases, their original-sale-cohort refunds and swaps,
not Layer, wallet cash flow or a book/recipient high-volume drilldown. No
production migration or deployment. Test exact accounting, queue recovery,
backfill, purchase overhead and large histories before accepting.

## Layer reporting

Layer has its own durable two-source work queue, migration-fenced historical
ceilings and 256-key transactional batches. Paid terms use their original
purchase day and exact wallet debit; revocations use their actual revocation
day and count by reason. Revocation is not proof of money returned. Site and
per-Layer day buckets (scope 0 or positive Layer ID) are updated atomically.
No unique purchaser count, commission, payout or allocation is inferred.
HTTP reuses the same administrator authorization, 950 ms deadline and shared
report permit. Each scope reads at most 180 days; an incomplete projection
returns unknown. The extra queue append is part of the posting transaction:
verify overhead, crash recovery and privileges before release.

## Publication and explicit continuation trends

Reuse B's ordered first-release facts and C's retained deduplicated demand.
A background task refreshes one closed UTC day at a time (180 days, indexed
16,385-row sentinel per source, 150 ms SQL deadline); the site reads only
stored daily rows. Missing or overflow days are unknown. Snapshots can differ
in capture time; the range is disclosed. Deleted source facts are not restored.
The authorized author page uses indexed single-book period reads with a
4,097-row sentinel, not a full-catalogue scan. This is a bounded initial
implementation, not a precomputed high-volume per-book projection. Explicit
requests are not proof of chapter-to-chapter reading transitions.

Author continuation uses two adjacent mature completion cohorts ending seven
closed UTC days ago. One account per book and cohort is enrolled at its first
retained verified completion in that cohort. Another verified chapter start
strictly after completion and within 168 hours is a continuation. A missing
or mismatched proof or either 4,097-row sentinel makes results unknown;
counts below 20 accounts are suppressed in HTML. This is not an immediate
next-chapter click or a guest measure. The initial author drilldown is a
bounded indexed read, not yet precomputed for high-volume books.
