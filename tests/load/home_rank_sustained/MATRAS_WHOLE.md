# MATRAS-07 — whole disjoint-tier grouped index

Evidence-only child of #1881. Never merge diagnostic files into main or relax workflow allowlists. No production query, ACL, migration, serving code, dependencies, VPS or feature flag changes.

## Accepted specialized evidence

#1881 workflow 49348223356, both jobs 151861929505 and 151861930125 passed. All 40 paired cases, 600 timed updates, exact generic rank/select and mixed churn. At 1M ID keys, flat/sequential/grouped:
- 1 edit: 31,751 / 1,885 / 916 ns.
- 64 dispersed: 82,132 / 110,765 / 42,002 ns.
- 1024 dispersed: 846,384 / 2,509,584 / 725,324 ns.
- 1024 adjacent source ranks: 252,158 / 2,015,289 / 31,096 ns; sequential 29,209 new nodes vs grouped 22.
- Read triple: 426 / 385 / 360 ns.
For date/ID 1024 dispersed: 1,321,605 / 3,135,210 / 1,095,681 ns. All 20 measured 1M update scenarios favor grouped over flat; some 100k regressions remain. The first 1M ID single-generation estimate is 8,218,792 bytes flat vs 8,500,032 grouped. No claim of total index memory reduction, allocator telemetry or HTTP improvement. Full workflow acceptance remains distinct from targeted experiments.

## Whole-index trial

Use existing disjoint TieredIndex as the flat comparator and RankedIndex as the independent serving-selection oracle. Grouped directory covers source records, raw public bounds, and recent/walk/campaign partitions for all three access tiers. Ordered net secondary mutations cancel unchanged membership. Source Entry equality ignores metadata: explicitly remove old IDs and insert updated payload in two grouped passes. A single-pass payload rewrite remains a potential optimization only if measured.

At 100k and 1M, test balanced access/visibility fixture and all-basic/all-public/organic high-membership fixture. Ten ordered edit batches per fixture, including metadata/ACL/campaign/deletion transitions, inserts at ID extrema, deletion and missing deletion. Compare every source payload and complete secondary membership, exact ordered IDs against dense oracle, old generations, and rank/tree invariants. Five bucket values, three access tiers, five Hide inputs, invalid/all-hidden. Empty, campaign-only and single-tier cases. 1,925 selection cases per scale (3,850 total). 40 update scenarios, 400 timed flat/tree updates; dense rebuild timing is separately observational, not a fully paired arm. Read comparison on same inputs, 5 rotated repeats x 32 selections per arm, before/after changes. Record estimated single-generation and deduplicated retained-pair bytes. Report 64 MiB generation budget explicitly; do not assert budget success before measurement. Worst-case peak temporary allocations/RSS and real DB source are still unmeasured.

Binary fanout retained: no broad tree/allocator rewrite without a measured remaining bottleneck. If whole-index read regression or budget pressure persists, examine stable compact payload/separator representation and traversal cursor before introducing new allocator infrastructure. A real PostgreSQL journal bridge, concurrent generation publication and sustained FLOW-on HTTP acceptance are subsequent gates. No direct C port or copied Tarantool code.
