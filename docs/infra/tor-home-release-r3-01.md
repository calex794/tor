# HOME-PERF-03 / R3 functional candidate

## Evidence and gate
Diagnostic #1808 exact 6775ac7b, run 49015806685:
R3 2880/2880 ordered-oracle results, zero timeout/error/mismatch.
At 12 clients, both rounds: sparse 30k 1740–1900 qps p95 5.094–7.102ms;
dense 300k 1905–1911 qps p95 5.493–7.217ms; hot 303k (3000 newest
from one book) 1409–1411 qps p95 10.716–10.881ms. R0 and R1 hit
shared-memory ENOSPC/timeout under dense and hot loads, so the overall
diagnostic verdict failed; do not report a fully passing comparative run.

HOME-PERF-01/02 #1803 run 49015902970 artifact 16635079133:
batch control 14 median SQL commands / 5.5 acquisitions vs split 15/6.5.
At target 100 arrivals/s split 42/1487 complete, batch 18/1526 complete
over two rounds; both fail service goal. Do not merge #1805 based on
that evidence. R3 removes historical regrouping rather than just a
round trip. Full mixed-policy HTTP improvement remains unmeasured.

## Functional candidate
Exact R3 statement from experiment except table identity
tor_home_release_probe.facts -> public.home_release_facts.
No change to R0 visibility, current edition, free/schedule predicates,
order, limit or error contract. No caching book rights or final cards.
One additive migration: transactionally backfill canonical first-release
events, use ordered index, read-only application role, definer trigger
with fixed search_path for inserts/updates, FK cascades for deletion
and chapter identity changes, exact backfill parity. Composite chapter
identity index costs extra storage/write maintenance. This is a draft,
not deployment approval. Role tor_app is explicit and conditional for
fresh superuser-only migration tests; operator must verify live role
and grants. No historical migration edited. Migration version chosen
uniquely for this package, check pending migration ordering before merge.

## Tests and remaining requirements
Reuse existing real-author Save fixture pattern; compare actual ordered
IDs with independent unchanged R0 at caps 1/12/24; two releases per book,
idempotent retries, exact canonical facts, live book/chapter holds,
closed pool, invalid cap, deny app projection writes via privileges.
Foundation CI adds one serial invocation (61 / 176 total).
Fresh/upgrade migration replay and actual owner path must pass.
Before acceptance: independent nonempty upgrade/backfill, rollback
and concurrent insert/identity change/delete checks, dense write and
read cost including new FK index, all-hidden and empty shelf skew,
statement/maintenance deadline, exact mixed-home HTTP and safe rollback.
Do not merge until these are evidenced. No VPS changes.

## Installed-upgrade and concurrent publications

First functional CI 49019425798 stopped at one rustfmt import hunk,
before running migration or PG acceptance. Apply that exact hunk.
Rebase onto accepted mixed home main d7ceae8d (no overlapping paths).
Extend the existing migration smoke with a strict R3 boundary:
four pre-migration first-release facts including a held book,
two publication pointers without release facts, full canonical snapshot,
exact backfill comparison, intentional subtransaction rollback,
then a real source insert observed committed in a separate statement.
The migration fixture uses synthetic source rows, not an author workflow.
Runtime acceptance additionally performs concurrent real owner Save
requests on two books and checks both committed facts, then ordered
R0 parity. Explicitly revoke app EXECUTE on the trigger function as
well as direct write privileges. No runtime query change.
Still required: read/write overlap and identity-mutation race tests,
write/index cost, pathological ineligible prefix and mixed HTTP evidence.
No migration applied outside CI.

## Historical schema compatibility

Exact c277fef2 CI 49024883185: migration job emitted
HOME_RELEASE_R3_UPGRADE_ROLLBACK_PASS; real runtime
release_projection_preserves_order_caps_and_live_authority passed
including concurrent owner Save and live hold checks. Two separate
jobs failed: historical REC13 browser on the legacy192 database
returned 503 navigating to a home recommendation; this schema is
intentionally pre-projection. Preserve that historical runtime
contract by retrying the exact original R0 only after SQLSTATE 42P01
AND a separate to_regclass confirmation that home_release_facts is
absent. No fallback on timeouts, permission errors, other missing
relations, or a present projection. No normal-path extra query.
The legacy browser acceptance remains unchanged and is the regression
test. A second failure in book_delayed_schedule_pg expected book
1075 but claimed 1224. Its global scheduling/fixture cause is not
established; do not modify that test or production scheduler to hide
it. Re-run the full suite. Sync to HOME-04 accepted main 8114b2f1,
no overlapping files. Not approved for production deployment.

## Concurrent identity and read visibility gate

Keep the already accepted installed-upgrade snapshot and source rollback
evidence. Add an independent PostgreSQL concurrency test to the existing
migration job, using only the unused publication pointer from the
ci:r3-upgrade fixture in tor_migrations_upgrade. Two ordered interleavings:
release event insert then chapter reassignment, and reassignment then
release insert. Require actual observed blocking via pg_blocking_pids,
not a scheduling sleep. A separate repeatable-read transaction spans
both commits; a read-committed observer must see only committed facts.
Compare canonical/projected identity and release time during each
transaction and after commit; require exact global parity. Also check
source deletion cascade, rollback restoration and committed cleanup
of this synthetic fixture. All sessions have bounded timeouts and
are closed on errors. No production query, migration, or permissions
changed. This test assumes the same-owner fixture reassignment and
synthetic event deletion are allowed by the installed schema; CI
must establish that assumption. Read/write cost, pathological skew,
maintenance timing, and complete mixed HTTP capacity remain open.

## Independent write-cost and hidden-prefix gate

Run 49049131572 at 9762cacb passed Integration CI 25/25, repository
rules, static scan, installed rollback and both observed contention
interleavings. Mixed HTTP diagnostics #1813 (run 49126949176) used
R3 with M9b; complete at 5 RPS, still overloaded at 25/100 RPS.
This is not a standalone R3 merge acceptance.

At the exact installed pre-R3 boundary create an independent,
disposable PostgreSQL clone. Seed 30,000 recent held releases, 30
older visible releases and 1,000 pointers without a first-release
event. Compare the original schema and the actual additive migration
on identical logical cohorts: chapter creation and release insertion
batches 1/100/1000, three repetitions each, 36 committed writes.
Reset the batch after each sample; verify exact source/projection
parity after post-migration writes and cleanup. Measure statement
execution, separate synchronous commit latency, EXPLAIN WAL records,
bytes and full-page images, buffer dirties, relation/index size and
migration elapsed time. The pre/post sequence is not randomized and
does not control WAL checkpoint/cache history; EXPLAIN WAL excludes
commit-only/deferred work. It measures the real synthetic SQL
inserts, not full owner Save throughput. Report raw samples as well
as medians; do not infer a production write SLA from this small run.

In the same clone after migration, extract unchanged R0/R3 runtime
SQL and compare complete ordered rows for caps 1/12/24, with a
30k hidden prefix and with every book held, two reversed arm
orders (24 reads). Each arm uses a rollback-only transaction and
750ms experimental statement screen; record timeout explicitly,
never replace it by an empty result. Any timed-out pair fails the
screen after all samples are emitted. Drop only the clone created
by this run; original retained upgrade and real-author acceptance
fixtures are untouched. No runtime or migration changes. This test
does not establish continuous writer contention, production
maintenance window or complete mixed-home acceptance. No merge or
deployment while gates remain open.

## R3 measured cost and adaptive alternatives

Run 49132356240 migration job 151138797003 at 4c2d1a16:
36 committed writes and 24 reads passed the 750ms screen.
At batch 1000, chapter insert median 13.101 -> 14.042ms;
release insert 14.976 -> 29.656ms, separate commit
0.478 -> 3.947ms. Added projection 3629056 bytes and chapter
identity index 991232 bytes; migration 365.6ms. Root EXPLAIN
WAL counters are not total transaction WAL, and omit trigger/
deferred work in these results. Add cluster WAL insert-LSN
delta before statement through commit; still approximate due
to possible concurrent background WAL and full-page images.
Do not infer production write throughput.

The hidden-prefix gate exposes a real performance defect:
30k hidden newer facts, cap 12, R0 19.088–19.384ms versus
R3 310.884–311.621ms. All-hidden R0 5.17–5.63ms versus
R3 60.90–64.90ms. Same rows, no timeout. The original R3
ordered path should not be merged on correctness alone.

Compare R0/R3 with R4 bounded raw ordered prefixes of 128 and
512 facts, and R5 moving the live book predicate outside the
per-chapter lateral probe. R4 accepts the fast result only
when K distinct authorized books are present. Otherwise it
discards the partial result and uses the exact R0 grouping in
the same statement/snapshot. No post-timeout retry, no stale
authorization, no approximate cap. Descending release/book
ordering makes the full prefix proof exact even at timestamp
ties. Require the slow branch to perform zero relation scans
when the prefix is sufficient. R5 merely enables alternate
join plans and may still perform poorly.

Four distributions (all visible, 30k hidden prefix, one
eligible hot book among the recent facts, all hidden), caps
1/12/24, forced custom and generic plans, 5 arms = 120
samples. Exact ordered R0 parity for every completed result;
record timeout separately, never consider it an empty result.
This is comparative screening on the existing 31k-chapter
clone; no winner promoted, no runtime or migration changes.
Broader dense/hot 300k concurrent acceptance remains required.

## HOME-PERF-15: promote R5 in the release projection draft

Separate arena #1808 run 49134209625 at 956db270 measured all
80 stages, 9600 requests. R5 2400/2400 exact, no timeout or
error; R3 2015/2400, R4-128 1661/2400, R0 1018/2400.
Overall workflow failed because competing arms timed out or
encountered shared-memory allocation errors. It is not a green
arena. R5 dense p95 4.34–12.79ms; 95% held 4.676–12.415ms;
all held 46.219–201.55ms (still a noticeable worst case).
Select R5 based on its correctness and robustness, not a claim
that it is fastest for every profile.

Install precisely the measured R5 query in this open draft,
changing only the arena's fact relation name to the already
installed production-grade projection. Verify equality against
the original R3 -> R5 transformation. Keep original R3 in a
test-only SQL reference; rerun the 120-arm comparison and
the 24-read adverse screen against actual runtime R5.
The existing migration and its write costs are unchanged.
Extend real owner publication acceptance to check book access
tier and the case where both chapters of the newest book are
held, then restored. Reuse exact original R0 order oracle and
existing rollback/concurrency/privilege checks. Historical
absence compatibility is unchanged; no retry on timeout or
permission error. No change to public release semantics.
Requires new CI on this head and whole-home evidence before
merge; keep #1813's G0/G1 HTTP experiment on R3 for isolation.

## HOME-PERF-20: combined whole-home evidence

#1813 a89601f0, run 49147646953, job 151186963607: all 16
paired HTTP stages passed. M9b + G0i + H0 fixed, compare R3/R5
in two reversed rounds on 100004 catalogue books. R5 full pages
152/152 at 5 RPS, 751/751 at 25 RPS, 3002/3002 at 100 RPS.
100 RPS p95 33.43 and 30.51ms, zero dropped iterations or
REC/ACL/release/HTTP errors. R3 also full (3001/3001 at
100 RPS), p95 50.88 and 29.45ms. These are short 15-second
stages on a shared CI runner, not a long-duration production
SLA; do not attribute cross-run improvements entirely to R5.
Retain R5 for its previously established skew robustness.
The R5 query in that load run is the exact current branch SQL
with only a trailing newline added to the diagnostic include.
H1/H2 passed 17 same-snapshot parity cases but neither met the
four-profile performance gate; retain H0.

Synchronize this production candidate with main 265d7620
(G0i accepted and merged, PERF-STATIC parent fix already
accepted). The 14 R5 paths and 45 upstream changed paths
relative to bb892d8c are disjoint. Preserve all upstream
blobs and all R5 blobs except this evidence note in the
two-parent merge snapshot; rerun fresh/upgrade migration,
real owner, concurrency, rules and advisory checks. No
runtime or migration rewrite. Live migration lock/size
budget and deployment are separate actions.
