# HOME-ALGO-01 — candidate selection architecture arena

Diagnostic draft only. Do not merge this branch or deploy it. M0/M2/M3
SQL screen on a44a5b46 (run 49050618824) passed all 14 parity cases.
M3 median execution 604–610ms versus M2 265–273ms; no HTTP stages.
M2 remains insufficient for repeated whole-catalogue work per request.

First round isolates CPU selection from PostgreSQL, HTTP, network and
the final allocator. Each arm receives the same deterministic snapshot,
resolved campaign winner IDs, live eligibility facts, viewer tier and
Hide set. It reproduces the current 256 editorial / 512 total candidate
budgets, active campaign exclusion, recent quarter and rotating ID
walk with wrap. No title, campaign weight/receipt, A4 recommendation
features or final 40-card allocation are measured. No comparison to
actual SQL latency is valid: source materialization, verification, live
authority, owner metadata and rendering remain outside this benchmark.

| Arm | Approach |
| --- | --- |
| scan | Full scan and independent sort-based reference |
| M4 | Precomputed ordered pools per access tier |
| M5 | Shared sorted arrays, live per-candidate filters |
| M7 | Shared sorted arrays and dense rank-space bitmaps per tier |

100k and 1m books, dense and sparse eligible populations; 8 profiles
including guest, basic, adult, pro, many exclusions, invalid session,
all hidden and wrap. Four rotations of arm order (512 measured read
samples, including 128 oracle reruns). Require exact ordered pool
equality, unique IDs, correct source classification and eligibility.
Also test empty and 64-bit word boundaries. Preserve raw CSV, index
build time, allocated heap capacities, aggregate process peak RSS and
median/p95. RSS includes all arms, not a per-arm memory comparison.
No production dependencies; standalone Rust edition 2024, pinned
workspace Rust version, Clippy diagnostics. No DB or live traffic.

Next rounds:
- M6 genre/tag inverted postings, M8 Roaring, M9 hybrid, only after
  defining a shared ranking/filter contract; don't conflate tag
  personalization with the existing mixed policy.
- Measure updates, simultaneous rebuild/read, generation size and
  bounded memory, contention at 1/4/12 clients, cancellation and cold start.
- Export canonical metadata and compare exact SQL pools in the same
  database snapshot; validate actual age, audience, session, campaign
  revisions, and allocator output. A cached index can suggest IDs only:
  final live authorization and freshness checks are mandatory. Fail
  closed if freshness/coverage is unknown; no cross-user response cache.
- Validate a bounded refresh/invalidation protocol, then pair full
  mixed HTTP with existing production policy and unchanged deadlines.
- Do not pick a production winner from a CPU-only synthetic benchmark.

## Round 1 evidence and round 2 concurrent replacement

Run 49114588630, commit 371dde60: all 512 timed ordered-pool
comparisons passed. Dense 1m median / p95 milliseconds: scan
149.7221 / 185.0324, M4 0.8181 / 3.3667, M5 0.7337 / 3.1725,
M7 0.3943 / 1.2997. Index buffers M4/M5/M7 42.290/14.629/15.236
MiB; common synthetic snapshot 30.518 MiB. Sparse 1m p95
0.2288/0.2467/0.1495 ms respectively. Clippy emitted three
manual_is_multiple_of warnings; fix them and make warnings fatal.
Register the new workflow in the existing performance workflow map
rather than relax the architecture guard. Independent current REC13
browser acceptance failed at the editorial event counters (not
diagnosed here; no production sources changed by this PR).

Prioritize the concurrency and refresh risk before adding more
structures. Round 2 compares M5 and M7 at 100k and 1m dense books,
1/4/12 threads, 2 reversed-order trials, 24 rebuilds and 17408
timed selections. Each read pins one immutable generation. A single
writer builds a new complete generation with 1000 deterministic
mutations plus explicit changes to selected candidates; then swaps
an Arc under a short RwLock. Barriers force old generation pins to
survive publication. Every read must match the independent reference
for its generation; all post-publication requests must see the new
generation; verify old snapshot parity and reclamation. Record build
(including copy), publication, two-generation retained buffer
estimates and request latency excluding early-empty requests.
Concurrent refresh-phase reads can observe either generation.
This models exactly one replacement, not a proven bound under
continuous rebuilds, stalled clients, partial invalidation or
real-time authority changes. No production authorization may rely
on these synthetic generation checks. M6/M8/M9 remain open.

## Round 2 CI corrections and compact rank array probe

Run 49115513357 stopped at Clippy large_enum_variant: box the bitmap
variant, without suppressing the warning. Round 2 concurrency numbers
are not available. Run 49115513311 found the new performance workflow
did not meet the manual dispatch / PG harness convention. Add guarded
manual dispatch on the exact diagnostic branch and a narrow CPU-only
architecture check (no DB, listener, service, network commands or
secrets). All other performance workflows retain the existing checks.

Round 1 measured M7 mask overhead of 15.236-14.629 = 0.607 MiB at 1m
dense rows; most memory is in the shared ordered ordinal arrays.
M9a stores those ordinals as checked u32 values rather than usize,
retaining identical M7 masks, ordering and per-viewer exclusions.
Database book IDs remain u64. This is not Roaring (M8 still pending)
and not a compressed-ACL cache. Build initially uses the same M7
arrays, so conversion's transient allocations and time are included
in the process RSS and build timer; only final buffer capacity is
reported per arm. Compare five arms with five rotations per profile
(800 reads), retaining boundary tests and exact ordered parity. Add
active-profile percentiles to distinguish real work from early-empty
requests. The existing M5/M7 concurrency test remains unchanged apart
from the Clippy correction. No production integration.

## Round 3 evidence and bounded small-Hide campaign rank probe

Run 49116273429 on 3d6dab68 passed all 800 timed comparisons,
17408 concurrent selections, 24 rebuilds/reclamations, Clippy,
repository rules and integration CI. Dense 1m M7/M9a buffer
capacity 15.236/7.075 MiB, active-only median 0.5074/0.5049ms,
active p95 1.3867/1.7463ms. Compact storage saves memory, not
yet proven faster in active tails. M7 12-client refresh p95
9.1349ms, two generations 91.504 MiB (payload only).

M9b adds an exact rank index for each tier's already eligible
campaigns: a compact ordered list and inverse ordinal-to-rank
lookup. For at most 64 hidden ordinals, subtract precisely the
excluded campaign ranks, translate the original rotation offset,
and read at most 256+64 entries with wrap. No campaign truncation
before counting, no changes to organic eligibility/budget or
allocator. Larger Hide sets fall back to identical M9a selection.
The 64 cutoff is a chosen experimental bound, not a measured
production distribution or a new product limit. The actual SQL
load fixture uses two Hide entries; prior synthetic basic profile
had 1% hides, so retain all old stress profiles and add two
small-Hide cases containing eligible campaigns and organic books.
Check exhaustive small campaign masks and capped wrap boundaries.
Six arms, six rotated repeats, ten profiles, 1440 timed reads.
Separate guest/two/64-Hide medians. Compare M5/M7/M9a/M9b in
48 concurrent rebuild trials, 43520 exact timed selections with
ten profiles; require all old generations reclaimed. No user
metadata persistence, real SQL, production changes, or deployment.
The priority is to establish a viable compact candidate generator,
then compare with real SQL and the final allocation. M6/M8 are
separate taxonomy/compression experiments and not implemented here.
