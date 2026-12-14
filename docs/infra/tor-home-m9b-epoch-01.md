# HOME-PERF-23a — production candidate-generation epoch (E1)

This is the schema-only part of M9b integration. Do not merge before the
combined runtime candidate and its acceptance are ready. Serving still uses
the original SQL and must not depend on this migration alone.

## Evidence and contract

Diagnostic #1808, run 49149401261, compared E0/E1 on 100k books and 10k
campaigns: 26 rollback cases, 4 lock probes, 1,200 committed writes.
At 10% relevant updates, 600 E0 revision increments versus 60 E1.
12-client committed writes/s: E0 831/872, E1 983/990; p95 23.594/22.000
ms versus 12.443/18.485 ms. These are isolated writer tests, not HTTP or VPS capacity.

Promote the measured transition-table symmetric differences into one
additive transactional migration. Books: identity, creation date, public
visibility/status, lifecycle, hold, deleted flag, access level. Audiences:
book identity and audience. Campaigns: identity, book, slot, status, start,
end and priority. Inserts/deletes/truncates invalidate conservatively.
Metadata, receipt and pacing target stay live. The epoch is not an ACL.
The app can read but must never mutate it or execute the trigger functions.

The fresh and upgrade migration smoke runs the actual installed triggers
and verifies role privileges (when the role exists), relevant/irrelevant
updates, campaign time edges and rollback. No diagnostic environment gate.

## Remaining promotion gates

- Audit the installed discovery view dependencies and the complete M9b
  selection/hydration contract; preserve the exact H0 query.
- Bounded generation refresh and memory, singleflight, no DB checkout
  while waiting, time-edge handling, live ACL and receipt verification.
  Fall back to the original live SQL on unavailable/oversized generation;
  never return stale or unauthorized cards.
- Exact fixed-snapshot allocation parity for real SQL rows, authenticated
  sessions, age grants, Hide, pacing, owner diversity and campaign receipts.
- Test simultaneous relevant writes, cross-table lock ordering, multirow
  imports, write amplification, long-running read/write and 1M books.
  E1 still serializes relevant writes on one row; no throughput claim for
  arbitrary write mixes. Test with the production role and grants.
- Plan DDL lock window and rollout; no VPS changes from this PR.

Do not merge the diagnostic branches #1808 or #1813.

## HOME-PERF-23b: opt-in runtime

R5 #1810 accepted 25/25, merged as 54423b9b. Bring that entire main tree
into this draft; the E1 schema paths and R5 paths are disjoint.
E1 migration job 151204115120 emitted HOME_RANK_E1_SCHEMA_AND_ROLLBACK_PASS
on both fresh and retained installations. Full head acceptance is separate.

Promote the measured M9b compact/ranked ordinal algorithm and unchanged H0
hydration. Source view rec_materializable_books is defined by
202611049992_s020_rec_tier_materialization.sql: books visibility/status,
lifecycle, hold, deletion, age tier and audience. These are E1 dependencies.
A numeric tier of 3 denotes absence from the view. Bounds retain the
original raw public/active/nonheld/nondeleted ID walk rather than using
viewer-dependent visibility. All owner/title/receipt/pacing fields are
loaded live in the same repeatable-read transaction as the authority query.
Hydrated IDs and winning campaign IDs must exactly match the selection.
The original SQL allocation and query remain unchanged.

Default PgEditorial::new still uses only SQL. Explicit new_with_ranked_home
enables the candidate path for acceptance; no deployment flag or live
routing change yet. The cache is shared across clones. Cold, busy, stale,
over-limit and mismatched generations return to exact live SQL, never an
old generation. A single owned asynchronous refresh holds the refresh
slot; no HTTP request waits on its mutex and no checkout waits for a
refresh. At most current/replacement or current/retired generation
buffers may persist; the 64 MiB generation limit is for resident
arrays, not total transient memory/RSS. Snapshot row limit 1,001,000;
more than 4,096 live Hide IDs also falls back rather than truncating.
One-second minimum spacing between refresh starts limits rebuild storms.
These refresh/fallback changes are not the measured diagnostic path;
actual opt-in load, memory, fallback frequency, cancellation, stale/time
edges and exact SQL/browser parity must be measured before activation.

No diagnostic environment variables or H1/H2 variants in the candidate.
Unit tests cover half-open time token and shared live visibility SQL.
Full PostgreSQL runtime comparison and sustained mixed workload remain
open. Do not merge or deploy this draft based on compile/unit CI alone.

## HOME-PERF-23c: installed PostgreSQL exact parity gate

Extract the original SQL execution and existing A4 row conversion into
shared internal functions. Compare the original query and the actual M9b
read-generation function in one repeatable-read transaction; unavailable
or stale is an explicit failure of the parity oracle, not a passing SQL
fallback. Compare every candidate field and exact ordered cards, including
winning campaign, revision, owner, title, current target, pacing eligibility,
bucket and time. The fixture has 720 books, 330 live campaign assignments
plus competing campaigns, age tiers and mixed ownership. Exercise guest,
basic, adult, pro-adult, invalid and revoked sessions, 1/70 Hide IDs,
live title and receipt updates without revision invalidation, and a hold
that requires a new generation. Verify cold refresh publication, a busy
slot forcing the original SQL without waiting, and a direct warm hit.
The tests run under tor_app in the foundation shard (62/177 invocations).

This is a new acceptance suite, not a passing result until CI completes.
Still required: deterministic time-edge and cancellation tests, oversized
Hide/failed refresh, cross-table write/lock-order tests and sustained
100 RPS/1M-catalogue evidence with actual candidate hit/fallback counts.
Default-off and no deployment remain unchanged.

## HOME-PERF-23d: transactional concurrency gate

Head de24fb22: rules, dependency security and static advisory passed;
integration preflight failed on rustfmt in three files, before PG runtime.
Apply exactly the emitted rustfmt hunks. Add an ignored real-app-role
concurrency test to the existing home_rank_pg_ foundation command:
a reader pins an old repeatable-read snapshot; a writer holds a relevant
book update and the uncommitted epoch; an independent metadata writer on
a different book must commit without waiting on the epoch. A competing
campaign update must demonstrably wait on the same epoch (pg_blocking_pids)
and commit after the first writer. The reader retains the coherent old
snapshot, a new transaction rejects the old generation, and a rebuild
must match the original SQL. Rollback must restore the source and epoch.
No production behavior changes. This test demonstrates one controlled
lock ordering, not absence of all cross-table deadlocks; multi-statement
write inversions, timeout/retry behavior, refresh retention and load remain
separate acceptance gates. No claims of passing before CI.

## HOME-PERF-24a: actual write-path deficiencies

Run 49159813212 at c04ce31a: both installed PG runtime tests passed,
including exact M9b/SQL rows, A4 order, live ACL and controlled overlapping
writes. Migration job passed fresh and upgrade. Of 25 Integration jobs,
23 passed; demo/tests failed on one Clippy type_complexity warning in
the comparison helper and ci-required failed as a consequence. Give
the card key a type alias; no lint suppression.

Split INSERT, DELETE and TRUNCATE into separate statement triggers;
skip empty INSERT/DELETE transition sets and retain conservative
TRUNCATE. Keep the existing selective UPDATE comparisons. Pure no-op
UPSERT/DO NOTHING: zero increments; changed conflict update: one;
new audience insert: one. A mixed insert/update statement may increment
twice. Add installed fresh/upgrade tests including revision-only UPSERT,
changed UPSERT, empty statements on all three sources and actual deletion.
The E1 migration remains unpublished on main.

Add a bounded diagnostic for the feasible old write order in
recommendation_policy.rs. A locks book A and the E1 epoch through
an audience insert, B locks book B and demonstrably waits on E1,
A inserts a related-book FK referencing B. Require actual PostgreSQL
40P01 (not lock or statement timeout), exactly one committed writer,
one increment and complete victim rollback. This intentionally tests
the unresolved defect, so a green diagnostic is NOT permission to merge.
No change to the actual recommendation repository's write order in this
package; choose and test a remedy after the observed outcome.
No runtime selector change; no deployment. Default-off remains.

Synchronize with main f58cb769; its one changed roadmap document
does not intersect the draft paths.

## HOME-PERF-24b: remedy and regression for related-book writes

Run 49162743485 on ee483ad4: installed fresh and upgrade migration
smoke passed, including the new UPSERT and empty-transition checks.
Both demo/tests and foundation failed to compile only the new inversion
diagnostic: its helper returned Transaction<'_> tied to a borrowed pool,
although PgPool::begin owns the pooled connection. Return
Transaction<'static, Postgres>; no unsafe lifetime extension.
The old-order 40P01 reproduction has not executed yet.

The source-level lock inversion is sufficient to prepare a targeted
remedy in the draft while retaining the old-order diagnostic as an
independent control. PgRecommendationPolicy now locks the source Book
FOR NO KEY UPDATE (still serializes source settings, ownership and
ordinary Book writers, but compatible with FK KEY SHARE). Write the
related-book DELETE/INSERT before the audience CAS UPSERT. Keep all
operations in one transaction, existing eligibility/actor checks, and
existing expected-revision semantics. The audience write is last,
so no new Book FK lock is acquired after the home-rank epoch.
The new real-repository regression runs under the existing
book_related_pg acceptance invocation: explicitly hold target B
FOR UPDATE, observe the actual repository waiting on B, perform a
relevant audience insert on B and commit, then require A's repository
update to succeed with both epoch increments persisted. Also exercise
opposite links and revision-only UPSERTs through the repository.

This is a candidate remedy, not a confirmed runtime result. The old
raw-SQL diagnostic intentionally keeps the previous order; it must
reproduce 40P01 while the actual repository regression must succeed.
Other writer paths, deletion cascades and retention/load remain
independent blockers. No activation or deployment.

## HOME-PERF-24c: retained generations and failed refresh

Run 49168263605 and REC 49168263577 stopped on the same rustfmt
assertion in the new Books regression. The parent cecf8057 applies
only the exact emitted change, preserving the previous test scope.
Leave that parent run undisturbed.

The stacked diagnostic adds two real-cache PostgreSQL cases to the
existing home_rank_pg_ invocation. Hold an old Arc across publication
and a second invalidation; require the next refresh to be refused,
SQL fallback to remain usable, and retirement to end on drop.
Force a real closed-pool error and require the current generation
to remain published, cooldown to suppress repeated builds, and a
subsequent successful refresh to match authoritative SQL. Test-only
clock adjustments avoid waiting; no cache production behavior changes.
Separately hold the only pool checkout, start a real home request,
observe the owned refresh slot, cancel the request, release the
checkout and require the detached refresh to finish and serve a warm
hit. This checks ownership, not actual process RSS or load capacity.
Do not merge the stacked branch independently into main.

## HOME-PERF-41: short publication lock (separate candidate)

Based on #1848, preserving the original dense generation, exact H0 fallback, live RR authority/hydration, 64 MiB generation cap, row cap, Hide limit, one-second refresh spacing and default-off runtime. Separate the singleflight refresh gate from the short Arc/state mutex. The detached builder owns the gate from reservation through publication and old-Arc drop. It never holds the state lock while acquiring PostgreSQL, capturing the source or building the index. Publication is one replacement under the state mutex, with a second observed-token and retired-generation check. Drop large old buffers outside the state mutex. Reader clones the current Arc before its own transaction and MUST still validate the exact epoch/time; no stale-generation authorization or ranking shortcuts. A state-lock collision still goes to original SQL rather than waiting. While a build is active, stale readers may still take a checkout for authority and fall back; this is a correctness/lock-scope candidate, not a measured throughput fix.

Update existing #1848 PG retention/cancellation acceptance to observe the new gate, preserving their actual checks. Add an actual app-role PG test: occupy a dedicated one-connection pool to pause the real detached capture; direct cache hit under a valid old token on a separate fixture pool; actual hold commits, fresh old-token request rejected and exact fallback excludes the held Book; second refresh refused even with cooldown cleared; release checkout and verify atomic new generation, retained old Arc, refusal to create a third, recovery after drop. Existing concurrency, SQL parity and known FK inversion reproduction remain unchanged. No new dependency, no SQL or migration change, no diagnostic runtime switches, no main/VPS deployment. Still needs current-head integration and rules, rebase of #1840 stack, proven bounded compact incremental index/journal, memory headroom/allocator measurement, production-role write contention and sustained FLOW-on mixed load. No claim that E1's previously reproduced FK deadlock is resolved by a cache mutex change.


## HOME-PERF-43: compact runtime and installed bounded journal

Evidence: #1879 targeted jobs both passed, 40/40 real PG bridge, 2310 three-selector comparisons, 2016 churn comparisons, 576 generations, 230544 changed source records. At 1,001,000 source rows, estimated peak all-basic 56,806,968 bytes, mixed 56,344,192, sparse 32,486,104. At 1M real seeded PG source, final estimate 56,724,736 bytes instead of 113,681,496 in the cumulative prototype. Single-key token + journal + delta transfer + update 7.259ms vs 2,159.217ms full transfer in one isolated test; not HTTP or RSS evidence.

Promote only the measured immutable sorted blocks and disjoint tiers; retain the dense algorithm as independent test oracle. Generation owns a compact index Arc. Detached refresh reads exact token, journal floor, continuity, barrier and key cap in one repeatable-read transaction. Use bound D2 lookup for delta rows (missing ID = deletion); full snapshot on absent baseline, time edge, gap, barrier or >1024 keys. No change to live authority, exact H0 hydration/fallback, session/Hide limits, original allocation or default-off constructor. Zero-key refresh shares the immutable index. Bound source count before delta build, and estimated generation bytes before publication. Release database transaction before CPU build. Use short publication lock and singleflight from #1877. Background-only statement budget 5s (original request queries remain 750ms); chosen for measured million-row cold capture, not accepted SLO. No change to pool size, row/memory bounds or cooldown.

Additive migration installs protected journal and floor, keeps exact E1 projection and statement-trigger behavior, atomic 64-revision retention and 1024-key barrier. Lock source tables during initial watermark/trigger replacement (requires planned DDL window); same transactional epoch row lock, logical journal cap 65536, not a physical storage/vacuum guarantee. App role read-only, no execution of writer functions. Existing E1 migration not edited. Known FK inversion remains a blocker, not solved by this change. Need fresh/retained migrations, rollback and role tests, current-head CI and actual runtime parity. New normal PG acceptance verifies actual Cache refresh kind (zero-key shared index, single-key, stale rejection, history eviction, barrier, resumed delta) and full SQL/pacing/ordered allocation parity. All previous real cache retention, concurrency and cancellation tests remain.

Clean candidate on #1877, NOT a diagnostic workflow and NOT a deployment. #1877 CI not yet complete; rebase combined stack to current main before promotion. Independent FLOW #1868 25/25 Integration CI and all four workflows passed; not merged here. M2 live hydration, bounded fallback/backpressure, FLOW capacity/expiry and exact full-coverage sustained mixed HTTP tests still needed. Per-generation memory is an estimate, not exact resident/shared/transient RSS; gate remains 64 MiB. No main/VPS changes.

## Updated generation budget — 2026-12-14

Owner approved raising the estimated per-generation index budget from 64 MiB to 128 MiB. This supersedes the earlier numeric cap in this document; historical experiments and their original 64 MiB gates remain unchanged. The budget is an upper bound on the candidate index estimate, not preallocated memory, a process RSS limit, or a VPS memory limit. Current and replacement/retired generations may coexist and share immutable blocks; temporary capture/build allocations and request-local data are additional. One shared index per cache instance, not one full index per reader. Keep the 1,001,000 source-row cap, singleflight, two-generation retention policy, default-off serving, exact live access verification and fallback unchanged. Measure actual process RSS, concurrent request allocation, pool wait, full capture peak and sustained mixed HTTP performance before activation. No deployment or production memory configuration change.
