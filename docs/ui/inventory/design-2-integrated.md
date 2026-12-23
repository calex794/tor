# DESIGN 2 — integrated acceptance candidate

Base main: 51fc70a262fdefead9e9b85ff02166b48ed8b3c3
- #2015 66092e3b86686123c877347bd57211f5bece77ad — exact-head Integration 50906903450, 25/25 SUCCESS.
- #2017 88cd13d0734bb313c10180fceb15ea5b71a621f3 — exact-head Integration 50906896508, 25/25 SUCCESS.
- #2018 c214a971ea71a1d1db9385ac142ba799df7c89b3 — six workflow successes (including real disposable deployment
  VM 50919079478, EDGE, isolated HTTP load, architecture and fuzz); Integration
  stopped at four rustfmt hunks. All four corrected in this candidate.

Integration combines only these three parent trees, preserving source blob
identities for non-overlapping files. The three overlaps (RIL guard, RIL
mutation tests and storefront HTTP test) are merged by verified, nonoverlapping
base hunks, retaining both source changes. The feedback migration is additive.
#2014 CONTENT PROTECTION and #2016 security work are excluded. No main change
or VPS deployment is authorized by this candidate.

Public profile package cards reuse the bounded package-specific rating batch
(maximum 12, 30ms statement timeout) beside the existing cover lookup with
the same outer 150ms budget. Unavailable ratings are omitted; no placeholder
zero, no book rating averaging, no change to the original package offer or
visibility policy. Unit and existing HTTP tests verify no synthetic rating
before the vote and matching package-page/profile rating after the vote.

Acceptance remains open: exact-head integrated CI, feedback PostgreSQL and
HTTP behavior, visual comparison and real Chromium interactions; full library
totals and historic fact scope; explicit team publication contract (private
rosters remain private). Do not count individual branch successes as acceptance
of this new integrated tree. Do not start release before the outstanding
product requirements are resolved and exact main SHA is separately approved
for deployment.

## Final library functional slice
Integrated CI 50925984896 reached 23/25; the primary failure was the
Rust route registry test still requiring 494 unique pairs. The exact
expectation now matches the 495 classified pairs; no guard is disabled.

One actor/session-bound optional sidebar summary supplies all 12
navigation counts before pagination or search filters. Shared saved
eligibility, readable-purchase function, distinct all-book union,
resume predicates, current visible completion history and capped
unread release indicator (100 means 99+) are used. Single statement,
150ms database timeout, 200ms outer budget parallel to card metadata.
No synthetic zeros on timeout or a revoked session. History explicitly
describes first confirmed completions, not visits or repeated reading.
Layout links retain valid purchase and update cursors.
The C08 fixture asserts exact saved/all/favorite/read/empty values, no
history from manual state, live age/hold and wrong/revoked-session gates.
New exact-head CI and representative large-library timing remain pending.

## Final public Team attribution slice
The reviewed S028 public book-to-book shelf already exposes eligible
associated published books; the new named profile association does not
change that existing behavior. Private roster, invitations, descriptions
and analytics remain private. Additive migration 202999219561 makes
named publication default off and per-Book credit default absent.
A Team owner explicitly publishes only the name; each current Book owner
independently authorizes the named association of their own linked book.
Detach/re-attach and owner transfer clear stale credit via DB triggers.
Live actor/session, team membership, active canonical Book-owner role,
and locks are checked on each write. Existing Book ACL and monetary
facts are unchanged. One private POST on the existing Team-books
screen, RIL/EDGE registration and counts synchronized. Public profiles
show at most 12 named teams and six eligible credited books each, no
roster and no new public route. Member affiliation without a visible
approved credit is not shown. This conservative publication policy is
the implementation of the explicit-permission requirement, not a grant
of publicity to all historical teams. Existing S028 disposable tests
exercise actual owner/member consent, unauthorized writes, age exclusion,
unpublish and detach; exact-head CI still required.
Applied the five observed library Rustfmt hunks in the same candidate.

## Scope freeze: formatting and cascade repair, current main synchronization
On 6a2325f9, VM 50930937437, EDGE 50930937559, isolated HTTP load
50930937508 and PERF-STATIC 50930937430 passed. Integration 50930937493
stopped at two exact Rustfmt hunks; Repository rules 50930937839 identified
one new repeated mobile sidebar justify-content declaration. Both format
hunks are applied; sidebar properties are consolidated in the existing
desktop and mobile rules, with the same intended layout and no collision
baseline exception. New main 8bb3f18bcfffd1673cab4f6e0b2052ce00d57639 (#1919 HLL) has
32 changed paths relative to the original base, no overlaps with this
design tree. Preserve those exact blobs and add current main as second
parent, without mixing any other open PR. Full exact-head CI still required.

## D2-03 — observed mobile first-viewport repair
Integration 50934406903 on the synchronized 774f7f67 candidate produced
artifact 17496355749 (86 responsive PNG) and artifact 17496835282
(646 real-PG reader/desktop/mobile PNG). Reviewed the 48 home/catalog
matrix views, 24 library views, eight signed-in visitor profile views,
and ten author package/team views. These are first-viewport observations,
not a completed 166-prototype comparison. Home/catalog fixture has two
uncovered books; visitor profile fixture is empty and author packages are
drafts. New counts render in the actual library. At 320x844 the first
saved book is below the viewport because default filters occupy the full
panel. Use one native details disclosure, default collapsed on desktop
as well as mobile, open for an active filter or non-default sort.
The current-page count remains visible. Existing GET parameters, filters,
archive rights and script-free CSP are unchanged. Unit assertions and
reader-browser first-card geometry at 320/390, native expand/collapse,
active-filter and reset behavior added. Fresh exact-head screenshots and
CI are required. No new features. Remaining filled public package/profile
visual proof is not supplied by the existing empty/draft snapshots.

## D2-03 — final filled public-browser evidence and disclosure regression
Exact head 31a52b57 passed six companion workflows, including clean VM
install and recovery, EDGE, load, rules and fuzz. Integration 50937027235
passed 23/25; reader-browser stopped in the old 24-state library matrix:
a role-based locator cannot evaluate a hidden form inside closed details.
The matrix now explicitly opens the real disclosure for all original
two-column/control geometry assertions, then closes it and resets scroll
before the default screenshot. First-card viewport assertions retained
and extended across the existing mobile layout matrix. No runtime/CSP
or permissions change.

The existing disposable author-browser journey now reuses its already
site-approved solo-owned Book, private Team, owner, reader and guest.
Native forms explicitly publish the Team name and separately authorize
the Book attribution, create a Layer, review its composition and publish
a 30-day 1.25 PC offer. A distinct reader submits an actual rating and
escaped comment. Both guest and signed-in reader receive full-page
screenshots of the filled public profile and storefront in light/dark
at 320/390/768/1440 (32 total states). Verify the actual persisted
rating, comment, credit and permission-dependent controls; owner
moderation and hiding the disposable offer and Team are tested afterward.
No payment submitted, no purchase or grant created, no production data.
All prior private matrix assertions remain. Test-only changes; exact-head
execution and visual review of new captures remain required.

## Release polish: author package currency label
Design #2019 merged at 811ffe4923e70c143d4d2195d5e5244a51f0e3c7. Integration 50948403809 passed
all 25 jobs on that exact main SHA; Repository rules and Rust fuzz also
passed. The reviewed author package hero still had a legacy ruble
suffix. Replace the duplicate formatter with the existing integer-minor-unit
PC presentation helper. The value, storage, offer terms, purchase paths
and rights are unchanged. The real disposable D2 browser journey now
checks the exact published owner tariff for its existing 125-minor-unit
30-day offer, without a new purchase or fixture. Exact-head and post-merge
CI required for this polish; no deployment. No further feature scope.
