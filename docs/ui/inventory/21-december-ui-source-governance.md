# 21 DECEMBER - UI source governance, first slice

This is a repository-only candidate for UI-01 and the stylesheet-link part of
UI-02. It reuses Repository rules' existing architecture test discovery.
No additional workflow, package dependency, production stylesheet or HTML
renderer is changed.

## Ownership and delivery

The inventory `stylesheet-owners.json` records 19 physical web CSS sources,
three served URLs, and the exact ordered 17-member site-ui bundle. The
standalone FALLBACK stylesheet belongs to the separate signed release and is
not part of this web bundle. Adding a source or changing assembly order now
requires a reviewed inventory change. The two shared shells link site.css
then site-ui.css once. Optional surprise CSS remains separate.

## Existing exceptions

A source scan at base bcfc24ef found no literal @import or empty CSS blocks.
Ten existing !important declarations are recorded by file, property and value.
This is a narrow grandfathered ceiling, not a new approval for all overrides.
Removal is permitted; additions require deliberate review. Hidden controls,
reduced motion and carousel behavior must not be changed without browser
regression checks. The two legacy library-card overrides warrant separate
inspection rather than unconditional deletion.

## Acceptance boundary

The lexical and ownership gate does not pretend to be a full CSS grammar or
cascade analyzer. Complete UI-01 still requires parser-backed syntax checks,
duplicate declarations, repeated blocks, and reviewed cascade conflicts,
including legitimate media/theme/state overrides. Complete UI-02 requires
rendered HTML semantics, shared components, JavaScript hooks and CSP checks.
UI-03/04 require current real-browser geometry, themes, accessibility and
approved-design visual evidence. Existing green CI is not proof of those.
No new layout, feature, production change or VPS action is authorized here.

## Second slice: parser and template diagnostics

The existing rules job now uses an isolated Python environment with
tinycss2 and webencodings pinned to the PyPI wheel SHA-256 digests. No
runtime dependency or extra CI workflow. Eight synthetic parser fixtures
cover malformed declarations, exact duplicates, repeated blocks, cascade
context, nested values, selector groups and custom properties.

The full ordered bundle is parsed and reports structural syntax errors,
same-block identical declarations, repeated blocks, and repeated/overridden
properties across matching selectors in matching at-rule contexts. Syntax
errors fail the step. The other categories are review candidates, not an
authorization to remove CSS or an assertion of semantic redundancy.
The low-level parser does not validate every browser-specific property
or value or prove the computed cascade. Browser acceptance remains required.

The 35 source templates are checked for literal duplicate IDs/attributes,
inline script bodies/event attributes, reviewed external script paths and
inline style owners. Existing operator inline styles and script owners
are retained; no CSP relaxation. Rendered fragments and conditional roles
still require Chromium evidence. No CSS or HTML runtime changes yet.

Wheel metadata: https://pypi.org/pypi/tinycss2/1.5.1/json and
https://pypi.org/pypi/webencodings/0.5.1/json.

## Third slice: reviewed adjacent rules and browser matrix

The second slice passed 25/25 Integration CI and Repository rules (1,316
architecture tests and 8 CSS parser tests). Its source audit reported no
structural syntax errors, no identical declaration within a block and no
repeated complete block; 27 repeated properties and 103 changed-value
overrides across matching selectors remained as diagnostic candidates.

Exact duplicates now fail the parser gate. The first CSS cleanup removes
seven narrowly reviewed same-context selector/property collisions from
adjacent rules: dark reader/card text (two identical declarations), footer
link and reader-save colors, header login justification, continue-card
font size, book column gap, and property-index link color. There are eight
individual findings in those groups (two repeated, six overridden).
Specificity, selector membership for other properties and final values are
preserved. No unrelated shorthand, media or state override is removed.
Browser regression is required; this is not a complete cascade cleanup.

The existing appearance smoke extends its live server session with home
style (showcase/library/minimal) and catalog mode (grid/covers/list)
matrices: 4 widths x 2 themes x 3 modes for each page, 48 cases total.
It asserts unchanged book destinations, one main landmark and H1, no
duplicate rendered IDs and no horizontal document overflow, with the
appearance panel closed. It saves viewport screenshots in the existing
artifact when enabled and restores previous settings. This is demo SSR
coverage, not a substitute for real PostgreSQL roles, private forms or
manual comparison to approved design references. No new browser job.

## Fourth slice: real private surfaces and reviewed author title geometry

The third slice passed 25/25 Integration CI and Repository rules on
701e5d9a. All 48 public demo matrix cases passed; the CSS audit fell from
103 overrides / 27 repeats to 97 / 25 with no syntax or exact duplicate
findings.

Reviewed first-view images from run 50701055829, artifact
tor-real-pg-reader-desktop-mobile (17396622951): mobile and desktop
library empty/resume, private free reader, author book index (two books),
published workspace and project settings. Main actions and navigation
are visible, but the deliberately long book title in the author index
occupies many rows and stretches the card. The AUTHOR-V2 prototype
contains an explicit two-line clamp on .aw-book-title. Apply that
behavior to the current native author card link only: full escaped
title, accessible name, href, publication status and management action
remain unchanged. Existing long-title fixture now asserts computed
two-line geometry and clipping of the intentionally long value.
The title on the actual book/workspace page is not shortened.

Reuse native library GET switches and existing real authenticated
reader and author pages. The new in-place matrix covers 24 populated
library states (3 layouts x 2 themes x 4 widths), 8 book-properties
states and 8 private free-reader states. Assert actual system CSS
palette, rendered landmarks/IDs, no document overflow, unchanged
links/forms and existing actions. No extra navigation, session or POST.
Extend the existing author form/list/workspace matrices to 320px.
Extend the real purchased reader's existing two-width theme capture
with 768/320 x 2 themes, mask decrypted text, and restore the original
viewport and dark scheme. No additional purchase, grant, S3 retrieval
or browser workflow is deliberately introduced.

These are candidate changes, not a claim of new green CI or full manual
parity. Only selected baseline screenshots were reviewed; all approved
families and remaining routes still need evidence. VPS/main untouched.

## Fifth slice: compact saved shelf and collection controls

61ceaa8b passed Repository rules, FALLBACK EDGE and all 25 Integration
jobs. The Purchased V1 Recovery retry resolved the external PostgreSQL
ECR pull limit without a source change. All 92 matrix cases passed.

Review of the actual 320px saved shelf (run 50703405761) showed
unnecessarily tall stacked filters. Keep all four search/state/age/sort
fields, favorites and native GET actions visible: consolidate the
existing two-column desktop grid and retain it on narrow widths, with
smaller gaps and bounded text. Remove obsolete grid overrides rather
than adding another cascade layer. Browser checks extend the existing
24 saved shelf cases with paired-field alignment and action visibility.

The collection owner panel had plain submit buttons despite existing
approved form components. Reuse shared ui-input/select/textarea/button
classes, with ghost destructive actions, without altering methods,
URLs, input names, CSRF, revision guards, rating stars or permissions.
The existing synthetic collection fixture now runs eight theme/width
states in the same authenticated session; failures block its browser
suite instead of being logged only. No new workflow or database change.

This is a focused candidate; full visual parity of all inventory rows
remains unverified. No main merge or VPS change.

## Sixth slice: collection assertion and remaining native reader surfaces

The fifth slice passed Repository rules, FALLBACK EDGE and the public
browser job. Its reader-browser failure at collection-owner-light-1440
was caused by a too-narrow display assertion: grid items blockify
inline-flex to flex. Accept either computed flex display for visible
shared buttons and still require the shared class on all submit buttons.
Keep hidden deletion, CSRF, revision and geometry checks. No change to
the new library or collection presentation in this slice. The existing
24 shelf states still have to complete on the candidate.

Reuse the seven already implemented owner-only personal book/chapter
routes and the real mail fixtures. Extend each personal screen across
four widths and both system themes (56 cases), with original private
response headers, editor geometry/CSRF and reader wrapping. Require
capture rather than just logging a missed personal screen. Extend
the existing authenticated visitor profile, direct conversation and
unread mail notification captures (24 cases). The existing data and
permission journeys remain the authority; the additional matrices do
not add users, mutations or a new workflow. All new screenshots contain
only disposable fixture data.

The 80 new states and the collection fix require exact-head CI.
This does not certify every screen in the inventory or conclude UI-04.
No production or main change.

## OPS first slice: existing diagnostics, no duplicate runtime

The UI candidate 3edb5cde passed all 25 Integration jobs and all four
workflows (180/180 matrix states: public 48, existing private 40,
paid reader 4, collections 8, personal books and communication 80).
This does not certify all 166 inventory routes: optional diagnostic
captures still include unavailable routes.

OPS-01/03: the existing AVAIL array expands from 11 to 17 with actual
startup and cycle observations for ranking, achievements, referrals,
social notifications, support cleanup, and moderation-overdue bells.
Reuse the existing pool, poll intervals, per-pass limits and operator
authorization; do not add repository queries. Only actual changed-row
or newly projected results count as progress. Successful scans whose
return value does not prove a mutation use Pending, not a fictional
success count. A failed operation is not hidden by another successful
operation in the same round. Support cleanup uses a 3900s staleness
signal (hourly interval plus 300s margin); the other five use 180s.
These are review signals, not hard deadlines. Display last outcome,
duration, current cycle age and startup counts. The overview's attention
section promotes measured warnings and names missing measurements;
it never claims globally healthy status.

The new JSON launch inventory checks 39 named launch expressions in
eight reviewed startup roots and their relationship to the exhaustive
17-row AVAIL registry. Alternative launchers and wrappers are not unique
workers. Seven gap expressions (including the two FLOW signal loops)
are explicit; separate diagnostics are not falsely classified as local
heartbeats. This is a scoped lexical guard, not a proof of all async
work across the Rust call graph. Extra or missing named launch sites
and absent/duplicate AVAIL renderer rows fail architecture tests.
Queue estimates/dead letters for the additional workers and broader
launch coverage remain open.

OPS-02: the existing anonymous trace detail gains a bounded chronological
SQLx timeline, with interval union rather than sum as the observed HTTP
wall-time lower bound. Overlap, gaps, unmeasured spans, out-of-root
intervals and zero-duration roots are handled without fabricating a
database execution attribution. The archive, 128-trace ring, 8-span
limit, authentication and retention remain unchanged. No new tracing
or frontend dependency. Existing real PG operator browser acceptance
checks the 17 rows and continues to exercise the stored traces.
Exact-head CI and actual browser review remain required.

Main/VPS untouched.

## OPS second slice: remaining eight local cycles

Extend AVAIL from 17 to 25 rows without changing any existing launch,
SQL call, batch size, timer, S3 operation or retry policy. Record
external SEO import, mail reference handoff, G-09 diagnostic scheduler,
DROP runner/planner/activation, and the two FLOW signal loops. Each
uses the current observation array and monotonic cycle clock. G-09
keeps its 900s pause and four 150s budgets; its 1650s staleness signal
allows a complete bounded round. DROP uses 360s, SEO import 360s,
mail handoff 90s, FLOW 180s. These are diagnostic review thresholds.

Known disabled selections are reported from the actual startup gates,
not from HTTP environment reads. No successful startup is inferred
from an enabled flag. On multi-operation rounds the most conservative
outcome wins (timeout, failure, retry, progress, pending, idle).
Successful checks returning no durable change proof are Pending.
SEO sync true, new DROP candidate/activation/job, and recorded FLOW
observations are distinct kinds of progress, not published chapters
or proof of healthy remote dependencies.

The existing 39 named launch expressions now have a disposition with
no unassigned AVAIL gap in the reviewed eight startup roots. Separate
collectors/managed mail and CDN queue evidence stay separate; the
inventory is not a full call-graph or distributed health proof.
Tests check actual started/cycle call sites for all eight additions,
merge precedence, dense registry indices and all 25 rendered rows
in the existing operator browser. No extra job or dependency. Queue
depth/dead-letter evidence remains unmeasured for these additional
workers; do not invent zero. Exact-head full CI pending.

## QUALITY first slice: bounded read-only data evidence

Implement an explicit operator CLI (`tools/quality_guardian.py --scope all`),
using an explicitly selected libpq connection (PGHOST, PGUSER, PGDATABASE).
Three independent repeatable-read, read-only snapshots, 2 s statement
timeout, 250 ms lock timeout, 7 s process timeout; no server route,
migration, recurring scan, database write, new dependency or S3 request.

FLOW checks: closed-hour compact card bounds (clicks cannot exceed rendered
cards; clicks need not imply the separate one-second view), live page vs
retained receipt counts, expired unprojected work, exact seven-day direct
commerce aggregate vs canonical postings. The latter follows the purchase
day used by the current projector, refuses comparison during backfill or
pending keys and refuses a partial source beyond 4096 facts. A legitimate
anonymous purchase without a tracked click is not fraud. The operator
overview also exposes actual classifier misses with and without a matched
Axum template, without raw routes or identifiers; the legacy 15-code
Unknown family is not evidence of an unregistered route.

Finance checks: sale / platform / creator / buyer-debit linkage, refund
and reversal evidence, wallet tail, positive balances without journal
witness (attention only), creator wallet credits, unrevoked purchase pins,
and the existing Layer term evidence contract. Storage checks the historical
encrypted-release binding and bodyless edition digest; existing G-09
continues to own actual object LIST/HEAD/body verification. These are
metadata checks, not an external cash settlement or storage-availability
certification. Most checks sample at most 512 rows; report the cap and
scope, not a global clean bill. Pending, unavailable and incomplete are
not zero. Results contain counts only. Findings exit 1, incomplete exit
2. No changes to application rights, accounting, publication or repair.

The existing disposable migration job now runs the same queries and
rollback-only negative controls for partial receipt work, an extra
commerce aggregate, and a wallet/journal mismatch. Exact-head tests pending.
Broader source-to-aggregate reconciliation, full-history/line-level
financial checks, and remote storage evidence remain separate limitations.

## PERF first slice: protect optional fanout and correct resource evidence

OPS exact head 3030e12c completed 25/25 Integration after rerunning only
the failed ECR PostgreSQL pull and dependent required gate. All four
workflows succeeded. Promote the prepared QUALITY candidate as its direct
descendant and run one combined candidate, without a new workflow.

PERF-01: an advisory load-shedding pilot uses the existing local SQLx
pool's size, idle count and configured maximum. Only when the pool is
already full and no connection is idle, skip optional HOME shelf
selection before its parallel queries start. Keep base page, resume,
editorial, all authorization and commerce paths unchanged. Do not
return 429/503, change pool sizes, acquire a connection for measurement
or add a wait. The snapshot can race with a release; this is a
best-effort local pressure signal, not a hard admission limit. The
existing operator page exposes size/max/idle and a cumulative skip
counter, without a query or a new metric label. The actual savings and
degradation under load must be tested before a capacity claim.

PERF-02: preserve the existing generation/refresh singleflight and
live per-reader filtering. Deduplicate package preview authorization
lookup keys before the existing bounded batch (membership-only result),
without changing package order, contents or displayed counts. No
authorized HTML or personal state is shared. Broader micro-batching
is not claimed complete.

PERF-03: /proc/self/schedstat only measures the calling/main task, not
whole web process CPU. Use whole-thread-group user+system accounting
from /proc/self/stat and the actual AT_CLKTCK conversion from the
process auxiliary vector. Exclude child process CPU, retain no other
auxiliary fields, no new dependencies. Preserve missing data as unknown
and keep the previous sample on sub-250ms refreshes. Multicore percent
can exceed 100. Add parser and boundary tests. No host-wide or
monetary-cost claim. RIL's existing request/SQLx cost reports remain
distinct from process CPU and database server CPU.

Exact-head QUALITY/PERF CI, measured load acceptance and full historical
quality reconciliation are still open. No main merge or VPS change.

## Combined acceptance of UI, QUALITY and PERF

The sections above record the order of implementation. The following
checks extend those earlier stages and run in the existing workflows.

- UI-01 compares property collisions against the 94 overrides and 25
  repeats observed on the previous tree. Each key records both files,
  selector, property and kind. Deletions and line movement are allowed.
  Review any added occurrence and reduce the baseline when cleaning up.
  This check cannot prove the computed value or detect every change to
  the enclosing media context.
- UI-02/03/04 verify the shared shells' skip targets and accessible
  references. Chromium exercises Tab, Enter and the next Tab on HOME at
  four widths. The 48 HOME/catalog variants measure the focused link's
  text contrast and verify it sits above other elements. Full visual
  parity still requires individual review of the remaining surfaces.
- QUALITY-02 adds five retained-history checks. Run explicitly with
  `python3 tools/quality_guardian.py --scope history` and the existing
  libpq environment on an approved read-only connection. The standard
  set stays at 12 checks. A timeout is unavailable evidence. The
  600-entry rollback fixture includes one early discrepancy even though
  the final balance matches. No assumption of a zero opening balance.
- PERF-01 exercises 32 selections with every PostgreSQL connection held,
  then releases them and requires normal selection to resume. These
  measurements describe the optional selector, not HTTP throughput.
- PERF-02 checks 32 overlapping package entries map to 11 distinct lookup
  keys, retaining each package's order. Two simultaneous rank refreshes
  must share a single published generation. Live access checks still run
  when hydrating the cached ranks.

No production data, deployment or new background scan is required.

## HOME review

The 390px first screen from the public screenshot artifact 17404476146
showed two adjacent GET searches for the same catalog. Keep a single
native header form before the books. It submits q and sort=relevance,
supports suggestions when JavaScript runs and still submits without it.
Keep the main heading, genre links, promo insertion points and book order.
Remove the extra form and its obsolete CSS. Require one search landmark
in SSR and Chromium. Search by an actual public PostgreSQL book title
at all four widths and in the no-JavaScript case, checking the result
and draft exclusion. The catalog's separate filter form is unchanged.

## Saved shelf at 320px

In artifact 17403914265, the 320px standard and cards screenshots show
a title wrapped at one or two characters per line. The cover, title and
remove form competed for the same row. The page itself did not overflow.
Let the direct remove form occupy its own row at up to 360px. Preserve
the nested preferences and existing protected form. Measure the fixture
title in all 24 library states, requiring at least 120px and at most
four lines for that title. Check that the action follows the body on
the narrow screen. There is no height limit or title clipping in CSS.

## Administrative mobile review

Exact-head 9d41c3c passed 25/25 Integration CI and all four workflows.
Reviewed 48 mobile captures from the current real PostgreSQL reader,
recommendation and special-route artifacts of run 50801507776, including
the detailed audience table captures. This is a focused review, not
manual acceptance of all 166 pairs.

Confirmed defects in the 390px images: hourly/current-previous and
weekday report headers collapse into letter-by-letter columns;
system-mail limits and reconciliation use unstyled inline fields;
the pending payout form has unstyled reason/password/submit controls.
Use a dedicated hourly-series modifier for only the three actual
audience tables. Whole labels and values keep their intrinsic width,
while the existing focusable scroll region contains overflow. Extend
the existing real report fixture across 320/390/768/1440 without new
database reads at the two extra widths. Verify computed wrapping,
cell fit, page overflow and local keyboard-accessible scrolling.

Use existing admin-form, ui-input, ui-textarea and ui-button classes
for system-mail and payout forms. Keep all existing form methods,
actions, field names, limits, labels, CSRF, revision and authorization
checks. The reviewed checkbox remains a native input. Extend the
existing disposable operator GET layout capture and the real S039
posting flow to check actual shared-control geometry. No new mutation,
production credential, endpoint, dependency or workflow. Exact-head
CI and new screenshot review remain required.

## Notification preference form review

Exact-head ffbb3f0d completed 25/25 Integration CI and all four workflows.
From run 50808582865, inspected the actual 390px audience hourly table,
system-mail form and payout captures after the previous fix. Their
reviewed first screens now retain local horizontal table scrolling and
readable native form controls. The private notification-settings capture
in artifact 17442021311 exposed a different defect: general auth text
input CSS stretched native radio controls and separated their labels.
Scope the choice layout to this preference card, align each native radio
with its label and preserve a 44px label target. Apply the same dimensions
to the explicit email-consent checkbox, and remove negative help-text
margins on this card only. Preserve every action, field name, value,
checked state, consent condition and CSRF check. No change to external
mail or saved preferences.

Use the current disposable reader GET for four widths in both themes,
checking the radio/label geometry, fieldset bounds, exact four values
and one checked choice. Exercise ArrowDown/ArrowUp locally and restore
the original choice without POST. Email proof transport remains untested
by this visual slice. New screenshots and exact-head CI still required.

## Final mobile first-screen review (legacy forms)

The accepted run 50808582865 supplies both nonempty desktop/mobile PNG
entries for all 166 registered screens, matched within individual archives
across its ten relevant browser artifacts. Reviewed the first viewport of
all 166 mobile captures as contact sheets. This is not a full-page,
all-theme, desktop or approved-template parity certificate. Protected
fixture regions deliberately masked by the test are not defects.

Five observed legacy control groups remain after the separately submitted
notification preference correction: book report, group invitation,
related books, pending team invitation, and G-09 diagnostic controls.
Use existing shared input/select/textarea/button and action-layout classes,
preserving every POST destination, hidden CSRF, command key, value,
membership rule and operator permission. The book report's labels now
explicitly identify their controls. G-09 panels remain diagnostic-only;
no extra S3 operations or repository reads are introduced. Reuse existing
real fixture GETs at desktop/mobile widths to require shared classes,
visible geometry and protected forms; no new POST is added. No acceptance
claim before exact-head CI.

Prior exact-head PG load evidence: the real optional selector had all three
pool connections held, skipped 32 selections in 138 microseconds total,
then resumed after release. This is not HTTP throughput evidence. The
full isolated HTTP load workflow still requires a separate run. 

## Final isolated HTTP acceptance

Exact head bfdc4995 completed all four workflows, with 25/25 Integration
jobs successful and all eight notification-settings viewport/theme
checks passing. The five reviewed legacy form changes are its direct
descendant (6d5be9d0). Promote that candidate only after confirming the
previous result.

Include the three exact HOME fanout/admission/package selection source
paths in the existing isolated HTTP load workflow's PR path filter.
These changes affect the actual HTTP request workload. Keep selection
policy, unrelated CSS, templates and the rest of the web crate outside
this trigger. Do not duplicate the load job or change the established
k6 rates, thresholds, authentication fixtures or diagnostic stages.
The path-filter contract now checks this scope. The same candidate
must provide both the functional gate and actual localhost HTTP
evidence. The previous optional-selector microbenchmark is not a
substitute for the load results. High-rate failures must remain visible;
no capacity claim about the VPS follows from the shared CI runner.
