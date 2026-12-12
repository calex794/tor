# TOR-HOME-LOAD-01 — actual editorial homepage capacity

Reuse the existing TOR isolated HTTP load workflow and its 100k-book fixture,
k6 installation, migrated PG18 and optimized tor-web binary. Only branch
i/tor-home-load-01 runs this additional evidence step. No production changes,
new workflow or runtime pool settings. Current main is the control; run the
same profile with accepted A4 later for a comparable before/after. The test
keeps the existing 400ms promotion budget. It is an HTTP SSR read profile,
not browser/CDN/asset fetches or post-render impression-event load.

The home promo strip has 10,000 live assignments for 3,000 basic visible
books. Forty books have priority 100; duplicates have lower priority.
500 distinct fixture members each hide a known high-priority book, rotating
which book is hidden across 40 groups. Guests must receive all 40 highest
priority books. Each member must receive the other 39 and one authorized
replacement. Check the actual HTML book IDs, duplicates, no-store and HTTP
status, without depending on the 5-minute rotation order. An HTTP 200
with omitted/incomplete promotion is not successful delivery.

Four unloaded controls; steady 25/100/250/500 arrivals/s for 15s each;
1000 scheduled arrivals over 1s as a burst. In the burst, intended mix
is 500 guests and 500 distinct member sessions, with dropped iterations
reported. No claim that all arrivals started concurrently. Preserve every
failed stage and actual delivery/latency/generator evidence. A missing stage
or authorization violation fails the experiment, while latency, dropped
arrivals and missing promotions at higher load remain capacity evidence.
Compare only same-profile results; runner noise and existing fixture
state must be considered. Current fixture has sparse release activity and
no real S3 or browser-side exposure traffic, so it cannot establish full
production capacity. Do not merge this diagnostic-only branch.

SQL fixture sessions are disposable deterministic test identities, not
credentials for real accounts. Loopback-only DB, role, branch and CI
guards are mandatory. No runtime timeouts, admission, financial operations
or access checks are altered.

## Round 2 — repeat exact HTTP profile with A4

Baseline A0: exact diagnostic head f613b682, run 48990939071, job
150685055991, artifact 16624965185 (ID from completed log, not ZIP hash).
Control 4/4; steady target 25/100/250/500: complete 15/353, 9/933,
3/1544, 6/2320 processed requests; missing strips 338,924,1531,1690;
HTTP/cache errors 0,0,10,624. Burst 5/556 complete, 551 missing strips.
No ACL/duplicate violations. All loaded stages failed thresholds; a
successful diagnostic workflow does not mean capacity passed.

A4 production PR #1799 accepted on exact head 00d2b632: 25/25 CI,
Repository rules, PERF-STATIC and independently measured exact SQL.
Merged main commit cc1116dc. Copy the exact accepted serving source
(blob c53edf4d2672ae23783d80b2476308b3c938fc27) onto the original
diagnostic fixture branch; do not change fixture, load scripts, runner
settings, or 400ms budget between the A0 and A4 experiments. The
workflow checkout synthetic merge should contain that same source.
Separate CI runs are not identical hardware; compare delivery rates and
latencies, not an absolute production QPS claim. Keep A0 artifact.

## HOME-PERF-01/02 — same-runner batch A/B

#1805 exact head 0e238e01: Integration CI 25/25, Repository rules pass,
real publication/hold/restore test passed in foundation. Advisory
PERF-STATIC failed preparing immutable source snapshot, not a confirmed
regression. Not merged pending measured HTTP evidence.

Reuse the identical 100k fixture and legacy 40-promotion oracle from
#1803 with A4. Copy accepted query/service source files byte-for-byte
from #1805; the diagnostic home switch calls the candidate batch path
or standalone two-call path (using the same shared SELECT definitions).
This isolates batching, not every historical R0 SQL detail. One binary,
same runner/database, reverse split/batch and batch/split order, fresh
server per arm. Four-request control, 25 and 100 arrivals/s for 15s each,
12 measured stages. No changes to pool=3, 400ms promotion budget, A4,
session/visibility predicates or workload fixture. Higher stages deferred
until these pass. Fixture sparse in actual release events, not target
mixed HOME policy; this test cannot replace the dense release arena
or validate full recommendations.

Use existing RIL numeric SQLx observer/CI acquire instrumentation.
Header contains query completion counts, cumulative client query time,
successful acquire count, cumulative and max checkout time; gated to
exact isolated branch/database and explicit diagnostic environment.
Same instrumentation for both arms. Never emit identities, SQL text,
cookie or URL. Validate every successful response's numeric evidence
and retain failures/drops/full-card delivery separately. SQLx client
time includes transport; successful checkout includes queue/liveness/
connection setup. Cancellations and unmeasured tasks are not counted;
not server CPU or pure queue wait. pidstat and PG wait samples retained.
Do not merge the diagnostic branch. No production config changes.
