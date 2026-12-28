# RUST-MODERN-04D: combined diagnostic verification

Tracking: #1655. Diagnostic draft only. Do not merge or deploy this draft.

Main: 8f07eac5a183967645e4f59e5979b89cea8a864c

| Source | Exact head | Changed paths |
| --- | --- | ---: |
| #1653 Edition compatibility | b278c9c19033fb85d3a777b8fe6bdcd1100f93e4 | 147 |
| #1656 future_not_send | 1db4a1857216edc37ebb29ccede7261246937ecd | 3 |
| #1657 large_futures | fe7eb43f1c6e6fa8cfcacbe921ffe696bca5352a | 8 |
| #1658 significant_drop_tightening | 8a3dea9976e4600a0ed438207674696b916f227d | 3 |

159 distinct source paths, 2 overlaps. Starting from the edition tree,
copy 12 exact disjoint resource blobs. For each overlap verify that the
resource patch applied to main reproduces its complete source blob,
then apply the same patch to the edition blob:
- pg_pump.rs: retain named timeout result, box both terminal shutdown awaits.
- chapter_import_worker_contention_pg.rs: retain edition fixes, copy bounded
  snapshot and release lock before hashing.

Baseline: #1653 audit 48302614530, 4/4 successful, zero compatibility
diagnostics across all three profiles. Edition 2021, Rust 1.100.1.

| Profile | future_not_send | large_futures | significant_drop_tightening |
| --- | ---: | ---: | ---: |
| Default | 3 | 8 | 35 |
| Production | 3 | 14 | 40 |
| All-features | 3 | 37 | 40 |

Expected: three non-Send test futures resolved, eleven directly addressed
large future sites, two actionable significant-drop sites. Three parent
large-future sites require fresh evidence before further boxing.
38 significant-drop occurrences deliberately retained (04c report).
All-features has additional large-future findings; review separately.
No blanket lint suppression or gratuitous allocations.

Acceptance: inspect actual diagnostic rows from all three compiler
profiles and verify edition compatibility remains zero. Run full
integration and repository checks, including AUTH, RIL, import, refund,
REC, PACK and paid-storage tests. Keep source PRs until accepted changes
are in main. Actual edition migration is separate; no resolver or
dependency change. No runtime improvement claim without measurement.
