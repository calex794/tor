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
