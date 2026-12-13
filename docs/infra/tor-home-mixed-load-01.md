# HOME-PERF-07 — exact mixed homepage baseline

Diagnostic only, do not merge. Base 8114b2f1 contains HOME-02/03/04
and A4. R3 and batching not included. Reuse existing HTTP runner,
release binary and disposable PG18 dense100k seed. One new branch-gated
step, 45-minute diagnostic job cap; no second workflow. Existing
pool=3, mixed selection 250ms deadline, outer 400ms budget unchanged.
Only numeric SQLx telemetry added to exact isolated branch; no production
behavior or output change. No cache or additional storage dependency.

Seed 100k books, 10000 active assignments / 3000 distinct books, 500
synthetic member sessions, two different hidden books per reader,
40 held books and 30k synthetic canonical first-release facts.
No observation events or purchased/age-elevated accounts. No
browser/assets/CDN/post-render activity. This is baseline HTTP SSR,
not a real traffic estimate. Owner quota is soft and the existing
dense catalogue is largely unowned; keep owner-diversity acceptance
in the real PG suite, not a new ungrounded hard cap in this test.

Four sequential guest/member controls; 25/100/250/500 arrivals/s for
15s and 1000 arrivals in 1s, not 1000 exactly simultaneous connections.
Every 200 must render the exact 12 release IDs in current canonical
order. Within the top mixed strip: 40 distinct eligible cards,
<=10 editorial and >=30 organic, no hidden book, no misclassified
active campaign, exact winning campaign receipt. Static compact SQL
oracle independently exports eligible basic IDs and winner ID before
traffic; compare to each rendered article. Zero ACL/receipt/release
errors and complete numeric SQLx evidence required. Correct incomplete
responses, timeouts, drops and latency all retained; high-load failure
is a capacity observation, not a successful load target. Require
control success. No production config changes. Future R3 A/B must
reuse this exact fixture and policy; first prove 100 complete pages/s.

Record complete-response counter rate and completeness over attempts plus
k6 dropped iterations. Assert all eligible fixture IDs fit the compact
oracle, exactly 40 held books, explicit release aggregate ordering.

## Fixture correction after run 49026928170

No mixed HTTP stages executed: seed assertion failed with one aggregate
error, artifact 16640072996. The previous oracle assumed every eligible
book ID was within 1..100000 even though preceding purchase smoke tests
create additional legitimate books. This is a plausible fixture issue;
the original error did not identify which predicate failed.
Retain exact dense seed count (source identities), hold/campaign/reader/
preference/release counts, print individual measured counts, and validate
before committing. Bound eligible catalogue cardinality to 99000..101000,
not ID magnitude. Export sorted exact eligible (ID,winner) pairs for the
whole fixture and binary-search them in k6 SharedArray; unknown IDs still
fail, including held books, and exact receipt and membership checks remain.
No weakening of response completeness or authority. Keep the 100k dense
catalogue and existing earlier smoke tests. Also record seed output and
errors in the artifact. A second independent failure in foundation is
the existing global opening-slot fixture (#1816), not evidence of a
mixed-home regression; this diagnostic branch does not alter that test.

## Paired release-query comparison

Completed baseline run 49033526722 on b2b6db37:
control 2/4 complete, p95 408ms. At 25/100/250/500 arrivals/s,
0/276, 0/475, 0/1063, 0/2138 complete; burst 0/560. At 25,
100 arrivals dropped and all 276 HTTP attempts lacked the top strip.
At 100, 1026 dropped, 140 HTTP/cache errors. Successful-response
median cumulative acquire time 1642.869/6100.938ms respectively.
No detected ACL, duplicate, receipt or release order mismatch; not
a passing capacity gate. Full integration failed only at the shared
opening-slot fixture. That independent repair #1816 passed 25/25
and is now merged at bb892d8c.

Use accepted main bb892d8c plus the exact R3 candidate migration and
SQL from #1810 376afbce. The only diagnostic SQL switch is gated to
the existing isolated branch/DB; both variants use the same release
binary, projection-installed DB, same fixture and oracle, unchanged
HOME allocator, pool=3, permissions, cache-control and deadlines.
Two rounds reversed R0/R3 then R3/R0; per-arm 4 sequential controls
and 5,25,100 arrivals/s for 15s (16 measured stages). Low-rate arm
helps identify saturation even below 25. Preserve old higher-rate
baseline artifact; focus next on the actual service target, not
repeat failed 250/500 bursts. R3 controls must pass; R0 failures
remain evidence, not discarded. Same zero authority/release/telemetry
error gate. Record exact source/projection parity and total bytes
of projection and indexes. This does not isolate write amplification,
which needs a separate paired write experiment. No production change
or migration execution outside disposable CI; never merge this PR.

## R0/R3 paired evidence and M0/M1 organic candidate probe

Run 49038490898, exact c7968818, job 150838956200, artifact
16644199531, completed all 16 stages. Same catalogue 100000 dense,
99963 eligible basic including 3 legitimate additional IDs.
At 100 RPS round 1 R0/R3 actual HTTP 21.57/47.36 req/s,
p95 10000.79/4512.14ms, 79/0 HTTP or cache failures,
1024/585 dropped iterations; round 2 23.29/46.18 req/s,
p95 9640.95/4695.73ms, 0/0 errors. Zero full mixed pages at 100.
Control 2/4 for every arm. At 5 RPS over both rounds R0 4/151
complete, R3 10/152; at 25 RPS R0 1/636, R3 2/704.
No detected ACL, receipt, duplicate or release-order error.
R3 improves throughput but cannot fix mixed selection alone.

M0 exact current mixed SQL. M1 changes only the three organic
candidate traversals (recent, after pivot, wrap). Drive from canonical
books in the required order, correlated LATERAL OFFSET 0 into the
unchanged visible gate by exact book ID, and correlated active
campaign existence instead of scanning the materialized authorized
campaign set for each organic candidate. For an already visible book,
existence of a live campaign is equivalent to membership in active,
including campaigns outside the editorial pool. Keep editorial ranking,
budget, pivot, source caps, time snapshot, pacing and allocator unchanged.
The canonical created_at and ID ordering matches the visible view.
Use the diagnostic partial ordered recent index in BOTH arms; retain
M0 pre-index plans, physical index bytes and post-index plans. This is
not an approved production migration; index cost and plan shape matter.

Before HTTP, compare every candidate row including receipt, metadata,
pacing eligibility and bucket in the same RR transaction, sorted by
book ID; guest, four member sessions, wrong digest, revoked/expired
session and held newest prefix (mutations rolled back). Require
512 unique rows for normal fixture and zero for invalid sessions.
Preserve exact source SQL strings and custom/generic EXPLAIN JSON.
No arbitrary early candidate limit, no stale permission or final
shelf cache. Runtime 250/400ms and SQL 750/75ms budgets unchanged.
Both arms use R3, same new index and existing shared fixture.
Two reversed rounds, 4 controls + 5/25/100 arrivals/s per arm,
16 stages. Report completeness separately for guests and members.
Preflight plans are evidence, not proof of production speed;
M1 control must pass and every authority/release check must pass.
Do not merge diagnostic code/index. No production changes.

Preflight refinement: add the exact same actor/session validity
predicate redundantly to the outer canonical book scans so an invalid
session does not traverse the whole catalogue. The original visible
gate still runs inside every candidate lookup; no change in authority.
Expiry fixture respects the existing expires_at > created_at constraint
by using created_at + 1 microsecond, with the session already created in
the earlier committed seed. Measure diagnostic index build plus ANALYZE
wall time (not isolated write cost). All mutations roll back.

## M1 rejection and M2 set-oriented candidate

Run 49043264052 on b544e683, job 150854460930: exact nine-case
row parity passed. M1 custom-plan guest/member execution
858.178/1355.802ms vs M0 238.059/398.673ms; generic plan
1383.659/1400.248ms vs 381.546/402.250ms. Buffer hits fell
but execution time increased. Index 3170304 bytes; build plus
ANALYZE 1124.76ms. HTTP second-round control M0 2/4 vs M1 0/4;
at 5 RPS 8/75 vs 0/76, at 25 and 100 RPS both zero.
Second-round p95 at 100 RPS 2028.91/2543.66ms. Every M1
HTTP stage delivered zero full pages. Do not promote M1.

M2 materializes the exact same live visibility gate once per
statement, replaces the lateral active-campaign lookup with a
set join against that same result, and materializes eligible
organic candidates once before the same recent/pivot/wrap
selection. Preserve active winner, all rights/hidden/session
checks, snapshot, ordering keys, budgets, rotation and allocator.
No persistent cache or change to canonical SQL outside the isolated
CI switch. Unlike M1, M2 may scan the full eligible catalogue;
the benefit is only a hypothesis. Same diagnostic index in both
arms (M1 evidence is retained in the previous commit).

Nine same-snapshot row-parity cases, two pre-index M0 plans and
24 post-index EXPLAIN plans: guest/member, custom/generic, three
repeats per variant/configuration, alternating arm order. Save
all plans and the median per configuration. Only run paired
HTTP if M2 is at least 20% faster than M0 and median SQL execution
is at most 200ms in every configuration. This chosen screening
threshold reserves some of the existing 250ms mixed deadline,
not a new production timeout or a proof of capacity. Failure
is an explicit diagnostic result; do not relabel it as success.
If passed, retain the existing 16-stage HTTP program, separate
guest/member counts, complete-page oracle, and unchanged budgets.
No production migrations, settings, pool or deployment changes.

## M2 screening result and M3 canonical-join probe

Run 49047785499 on bbe3f536, job 150869287988: nine-case
row parity passed. Median M0/M2 custom guest 286.043/230.801ms,
generic guest 455.475/238.104ms, custom member 480.541/237.461ms,
generic member 484.698/237.953ms. All four failed the existing
200ms / 20% screening gate; no HTTP stages executed. Retain
M2 as a comparative SQL arm, not a production candidate.

The installed B-owned rec_materializable_books view joins the
canonical books and recommendation audience tables; the HOME
visibility CTE joins books again to recover owner_user_id. M3
uses the exact predicates of the installed view and the original
session/tier/hide predicates in a single canonical book join,
including owner_user_id from the same row. The remainder is
identical to M2, including materialization and budget/rotation.
This may eliminate duplicated lookup work, not the full catalogue
scan. This is diagnostic only: no alteration to the security-barrier
view, grants, production migration or role permissions. The probe
must execute with the unchanged application role. Do not merge this
inline authority copy; a successful result would require a B-owned
interface and separate live-authority acceptance.

Compare all visible metadata rows as well as exact candidate rows
for every case inside the same transaction. Include the nine old
cases plus guest/basic/adult/pro and revoked-pro audience/tier
fixtures (five rollback-only cases). The synthetic writes use the
same disposable app database; CI must establish their validity.
36 post-index EXPLAIN plans (three variants, four configurations,
three rotating repeats), two pre-index baseline plans. Preserve the
M3 screen against M0; if passed run the same 16-stage HTTP M0/M3
comparison. No persistent cache, no timeout increase, no deployment.

## HOME-ALGO-05: offline PostgreSQL snapshot bridge

M3 rejected: run 49050618824, 14 parity cases passed, but M3
604–610ms versus M2 265–273ms. No HTTP runs.
Independent CPU arena #1825 at 8a14782f, run 49117437384:
1440 exact timed reads, 43520 concurrent reads, 48 rebuilds,
all CI green. Dense 1m M9b small-Hide medians 8.5/11.3/14.1us
(guest/two/64 exclusions), index payload 7.941 MiB. Active
mixed p95 1.3941ms vs M9a 1.3873ms. Not proof of site speed.

Pin exact M9b sources from 8a14782f in this diagnostic branch
under tests/load/home_rank_probe (five unmodified sources; main
only adds an offline bridge). Same preexisting isolated 100k PG
fixture. For each of the 14 prior authority scenarios, export all
canonical book/tier/owner/title and winning campaign metadata,
live viewer state and Hide IDs from the same repeatable-read
transaction as the unchanged M0 SQL oracle. Keep canonical
rec_materializable_books and exact live_campaigns definition.
Rust receives numeric fixture ordinals, returns whole visible ID
set and selected book/campaign IDs. Hydrate from the identical
captured metadata and compare all ten canonical output fields,
including revision, priority, pacing, bucket and timestamp.
Verify uniqueness, caps and expected fill; mutations roll back.
Case hashes and times retained; no snapshots or session material
printed. Rebuild index per case; not a production refresh protocol.
Report isolated Rust build/selection timing separately from
snapshot+oracle and bridge transfer. No HTTP capacity test until
parity is established. No production sources, permissions,
timeouts, migrations or VPS changes in this step.
Do not merge this diagnostic branch.

## HOME-ALGO-06: transactional generation and time fences

Run 49118989521 at 257d4cab: 14/14 complete visibility and
candidate row comparisons passed on 100004 books. Valid requests
returned 512 rows; bad/revoked/expired sessions zero. M9b CPU
9.0–9.9us for valid cases, index build 5.1–5.5ms, 982k bytes.
Snapshot+oracle 0.75–0.96s includes full export and legacy SQL;
not a standalone refresh measurement. Integration and rules green;
advisory PERF-STATIC failed before scanning, no evidence from it.

Test-only candidate epoch, after statement triggers on all DML
and TRUNCATE for books, book_recommendation_audiences and
editorial_campaigns. These are the current canonical global
inputs. Read epoch and materialize the candidate generation in
one RR snapshot. On every simulated request read the epoch and
fresh viewer state in a new RR transaction; use the candidate
snapshot only if revision and time window match. No cached
viewer authority. The time fence is the earliest future active
campaign start/end or hourly pacing eligibility boundary, with
an explicit lower bound to reject clock reversal. SQL oracle is
test-only. Offline replay still rebuilds Rust index for accepted
cases; not yet a persistent runtime cache or throughput test.

14 decisions cover initial guest/member, rollback and committed
hold/unhold, audience change, campaign pause and new generation,
live Hide/tier/session changes and unaffected guest. Separate
overlapping PG reader observes original revision/source during
committed mutation; fresh reader sees both new facts. Assert
read-only app epoch privileges and no direct trigger execution.
Logical clock probes exercise exact campaign start/end, pacing,
and backward clock boundaries. All writes are in disposable
fixture after the 14 prior parity scenarios; no production
migration. Global counter may serialize concurrent writers:
write amplification and lock contention must be measured, and
generation refresh must be singleflight and memory-bounded before
any production proposal. Do not equate MVCC snapshot consistency
with post-commit revocation of a response already in flight.
No production timeout/pool changes, merge, or deployment.

## HOME-ALGO-07: resident candidate index and singleflight replay

Run 49121758355 at 0087bea5 passed all 14 parity and 14 freshness
cases, four logical clock gates, grants and overlapping MVCC.
Integration and repository rules green; advisory scanner red.

Keep one M9b generation in a long-lived isolated Rust process.
Load accepts only the captured epoch/window; query separately
checks that token against the fresh database stamp before choosing
IDs. The coordinator serializes refresh ownership and the test
transport under one mutex; concurrent callers re-read authority
after refresh, never serve old data for a new epoch. The fast
request path reads only epoch, viewer/session/tier and Hide state,
not the full catalogue or M0. Compare 72 requests in six waves
of 12 clients against independent SQL oracles outside the timed
path (same revision and bucket; ignore wall-clock now_epoch).
Cold and committed hold/recovery require one build each; warm,
rollback and viewer revocation require zero. Inject a failed
capture and require an explicit error, then successful retry.
Assert the Rust process independently rejects a stale generation.
Record rebuild/transfer time, authority latency, selection time,
and resident payload bounds separately. The coordinator retains
one published generation and builds at most one replacement;
the 128 MiB diagnostic two-generation buffer envelope excludes
metadata/transport/RSS and is not a production memory limit.

This is a serialized test IPC transport, not production async
singleflight, a SQLx connection pool, an HTTP rate test, or a
complete A4 allocator comparison. The error injection covers a
single failed capture, not prolonged database outage or process
restart. No runtime source, production database or VPS changes.

## HOME-ALGO-08: in-process diagnostic HTTP arm

Run 49123642690 at 27150df2 passed 72 exact resident requests,
3 refreshes and 1 injected failure. 12-client warm max 130.7ms
(including psql startup), cold max 946.4ms; capture and build
469–472ms, Rust index build 4.6–5.3ms. Not HTTP results.

Move M9b core from the replay copy into one shared ads diagnostic
module; offline bridge compiles the same source. The separate
arena #1825 retains all comparison arms and concurrency tests.
Only the exact CI branch/database/variant guard selects this
new repository path. PgEditorial clones share one cache. The
fast path uses a fresh repeatable-read transaction for epoch,
viewer authority and Hide, selects numeric candidate IDs from
a matching generation, then hydrates at most 512 IDs using the
canonical live visibility and campaign winner rules. Verify
complete ID and campaign parity before handing rows to the
unchanged existing allocator. No response cache or cached titles.
No database checkout while waiting for refresh. One refresh owns
the mutex across capture and blocking build even if the request
times out; reject a third generation while an older pin survives.
64MiB bound per measured index+book payload, not a process RSS
limit. Refresh SQL keeps existing transaction limits. Cold errors
and refresh failures remain visible; no stale fallback.

Use the existing same-snapshot 14-case replay first, then install
the test-only epoch into the unchanged 100k mixed fixture.
Run original M0 versus M9b in two reversed rounds, control plus
5/25/100 RPS, R3 held constant. Two identical warmup requests per
arm; retain cold response/time separately, and require refresh
marker for each M9b arm. Preserve original complete-page, ACL,
release and SQLx gates. No deadline or pool changes. Previous
mutation suites remain in rank-parity mode, not run before this
HTTP fixture because they change its independent static oracle.
No claims until CI and actual measured evidence; diagnostic only,
do not merge or deploy. Exact final allocation comparison with
different owners and pacing, update contention, refresh during
load and production integration remain open.

## HOME-ALGO-09: measured HTTP outcome and phase attribution

Run 49126949176, f6d88fa1: all 16 stages measured; M9b
control 8/8 complete, 5 RPS 151/151, 25 RPS 213/707 and
100 RPS 111/1506. M0 zero complete at all stages. M9b p95
control 112–119ms, 5 RPS 121–129ms, 25 RPS 1852–1898ms,
100 RPS 6194–6455ms. At 25 RPS complete/scheduled 213/752;
at 100 RPS 111/3002. No ACL, duplicate, release or HTTP
status/cache failures observed; missing mixed shelf dominates.
Each M9b arm built once (~318–319ms, 6225232 bytes).
M9b 25 RPS successful checkout total p95 1453–1456ms,
100 RPS 5699–6058ms. This includes connection setup/liveness,
not solely queue time. No further algorithm claim from these
numbers. Integration preflight failed rustfmt (21 exact diffs
applied); dependency and repository rules green; advisory scan
still fails preparing its source snapshot.

Add bounded task-local numeric phase attribution in the exact
isolated homepage CI run: latest, releases, rising, public
covers/render, session, mixed candidate+allocator, mixed
covers/CDN, fallback and other. Wall durations include cancelled
phase futures (drop guard). Queries and successful checkout
durations use the existing SQLx observer, no SQL/identity text;
spawned background work stays outside the request scope.
Require exact equality of phase query/acquire counts and durations
with the existing request totals before accepting each header.
Retain per-phase med/p95/p99 and invocation counts across the
same 16 stages. No change to eligibility, DB pool, deadlines,
shelf semantics, allocator or production serving settings. This
is a measurement step to identify the next actual bottleneck,
not a new speedup claim. Full HTTP release readiness remains
unproven; do not merge or deploy this draft.

## HOME-PERF-14: attribute and optimize the separate REC catalogue panel

Run 49132041011 on 16249ebd: phase-attributed HTTP completed.
M9b 5 RPS 152/152 full mixed+release pages, p95 80.3–82.9ms.
At 25 RPS 238/711 completed requests, 41 dropped iterations;
at 100 RPS 86/1694, 1307 dropped. Median 5 RPS mixed phase
10.63–10.67ms, latest/release each below 0.7ms, other SQL
53.535–55.056ms. The latter is not yet a named phase attribution.
Code inspection: recommendation_http::decorate::append adds a
separate ten-card catalogue feed after the homepage handler,
and checks the actor again. Navigation also checks the session.
Do not remove the panel or change authorization to improve timing.
Add named REC actor/feed and navigation/renewal phase scopes.
Apply all five rustfmt hunks from preflight 151137150851.

G0 exact current catalogue fallback; G0i same SQL with a temporary
partial recent-order index; G1 same index and ordered books driver,
correlated LATERAL OFFSET 0 using the exact ACTOR_DISCOVERY_CTE,
same preference joins, feedback revision, seed exclusion and final
limit AFTER live filtering. No stored ACL, cached feed or changes
to contextual seeded recommendations. G1 selected only by the
exact CI guard and unseeded feed. Same-snapshot full ordered row
comparisons cover guests, members, tier/audience changes, missing/
suspended actor, held/hide prefix and expired/unhidden revisions.
Test source extraction, 36 plans in guest/member custom/generic
profiles. Require each median <= min(10ms, 80% of original);
choose qualified arm with best worst median. Index costs measured.
The threshold is a chosen diagnostic screen, not product acceptance.
Generate exact original-SQL ordered ID/revision oracle for all 500
fixture members and guest. Every HTTP response now verifies the
separate REC panel (including member CAS revisions). Keep old
mixed-shelf, release and phase-total gates. Run two paired reversed
rounds, same M9b and R3, G0 without added index versus winner with
index. Index-only arm keeps original SQL. Install/drop only the
test index between stopped server runs. No pool/deadline changes,
no production migration, main merge or deployment. Full-page counts
are stricter than previous tests because they include REC panel.
R5 won separate #1808 run 49134209625: 2400/2400 exact reads, no
timeouts/errors; overall run failed due to other arms, including
shared-memory exhaustion. R5 remains a separate release-shelf change;
do not mix it into this HTTP experiment.

## HOME-PERF-15: retry without unrelated runner package sources

Run 49137172482 at 36002501 stopped before seeding/measurement:
packages.microsoft.com returned HTTP 403 during apt-get update.
Integration and REC acceptance also stopped at the same three
rustfmt hunks (151153512581 and 151153512431). Apply the exact
format diagnostics. Scope APT only to the Ubuntu 24.04 runner's
existing ubuntu.sources and the existing signed-by k6 archive
using a temporary source directory. Retain normal signature
verification and fail on missing Ubuntu source, bad signature or
required download failure; no global source removal or production
environment change. No G0/G0i/G1 measurements from the failed run.
Repeat the unchanged SQL and HTTP acceptance with the stricter
REC panel oracle. R5 is advanced separately in #1810; keep R3
constant in this paired HTTP experiment.

## HOME-PERF-17 — established G0i gain, next measured bottleneck

Run 49137507703 at b9a68a90, job 151154612069: exact REC parity
17/17; selected index-only G0i, rejected G1 on generic plans
(398–403ms). Full HTTP at 25 RPS 751/751 scheduled, no drops,
p95 26.82–28.45ms; G0 180/751, p95 1968.66–1973.25ms.
100 RPS G0i 762/3002 full scheduled, 413 drops, 5 REC oracle
errors; entire workflow failed. At 25 RPS G0i mixed-phase
median 14.42–14.43ms, mixed SQL 13.26–13.27ms, REC SQL
1.305–1.312ms; at 100 RPS pool checkout delays dominate again.
No claim that all mixed SQL time is hydrate; screen actual
hydrate separately.

Move measured G0i DDL into independent #1835; do not merge
this diagnostic branch. Keep G0i and R5 constant in next paired
experiment. Port exact R5 from accepted #1810 b1bda348 (CI
25/25, all 120 small-catalogue samples), guarded same local
branch/DB only. R5 whole-home behavior still unproven.

H0 original selected-ID hydrate; H1 drive via deduplicated
selected IDs and correlated canonical visibility OFFSET 0,
same winner CTE; H2 same driver but per-book live campaign
winner ordered by priority DESC,id LIMIT 1, same current
campaign predicates and pacing expression. Retain all original
authority and verification of exact ID/campaign set, metadata
and allocator. No authorization from cached data, no query
timeouts or pool changes. Use 14 same-snapshot actual M0
selected sets plus explicit duplicate/missing/held IDs, empty
input and bad session (17 full-row comparisons). 36 plans
for guest/member custom/generic; require <= min(5ms,80% H0)
in all four profiles to qualify (diagnostic threshold). Choose
best worst median. If no candidate qualifies, still compare
R3/R5 with H0 and G0i held constant; no rejected arm used.
If one qualifies, compare H0/winner with R5 and G0i fixed.
Retain existing exact REC ID/revision oracle and all prior
HTTP gates, 2 reversed rounds, 16 stages. No production
deployment or overall 100 RPS acceptance until measured.
