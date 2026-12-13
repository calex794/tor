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
