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
