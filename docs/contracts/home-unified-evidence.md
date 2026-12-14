# HOME-UNIFIED — evidence register and acceptance order

Updated 2026-12-14. This register is a navigation/decision index, not a second product specification and not release approval. Source PRs and exact workflow artifacts remain the evidence. Keep one product candidate (#1890); diagnostic PRs must never be merged as runtime features. Before adding a new hypothesis check this register and the linked source. Update the entry after each exact-head result, including negative results. Do not equate an isolated microbenchmark or a PR's green advisory check with integrated acceptance.

## Product authority (Notion)

- [Home V1, §12 personalization](https://app.notion.com/p/43132a84beec814b9d35f00f4b2bafa8): up to 40 distinct books, initial cap 10 promoted, 80/20 personalization/exploration is a trial policy, owner diversity, canonical explicit interests/library/ranking, rights and exclusions before LIMIT, no individual advertising history. Paid off.
- [Prior NEwBOO recommendations audit](https://app.notion.com/p/3cc32a84beec812bb2dfda0801c43891): newest-only input bias and attribution gaps; do not treat clicks as reading.
- [Tarantool live indexes](https://app.notion.com/p/3dd32a84beec8190b74cc15e2d19496d): mutable secondary indexes are useful implementation techniques, not a reason to migrate the database.
- [YDB search read models](https://app.notion.com/p/3ed32a84beec81849aefc0cdc2b71db4): separate candidate acquisition and scoring, bounded recall/cost, exact security authority; not a recommendation to deploy YDB.
- [Rust memory profiling](https://app.notion.com/p/3f232a84beec816bbf4bd8e5267b0a7d): separate allocation ownership, live bytes, RSS, transient peaks and profiler overhead.
- [TOR PERF](https://app.notion.com/p/41832a84beec818891c1f641915a8b5b): isolate fixture/hardware/commit, measure actual completed requests, p95/p99, errors, dropped arrivals, waits and background progress.

## Evidence and disposition

| Item | Exact evidence / reference | Status and disposition |
| --- | --- | --- |
| Canonical taxonomy | [#101](https://github.com/calex794/tor/pull/101) e56af6d2, public partial GIN tag/fandom indexes | Merged; reuse normalized labels and live gate, no duplicate taxonomy service. |
| Candidate diversity | [#859](https://github.com/calex794/tor/pull/859) ec51f68a, chapter-end equal-score selection | Merged; reuse lesson that newest-only LIMIT prevents discovery. Different surface, not interchangeable with HOME. |
| Base HOME | [#1792](https://github.com/calex794/tor/pull/1792) 77fefd88, five workflows successful on that head | Open; consolidate via HOME-05 chain, not independent merges. |
| Explicit/weighted preferences and reservations | [#1817](https://github.com/calex794/tor/pull/1817), [#1843](https://github.com/calex794/tor/pull/1843), HOME-05C1/C2 contracts; #1862 cc59743b | Implemented in product stack: favorite 8, rank up to 5, latest 20 bookmarks up to 2/term, per-dimension maximum, sum 0–24, exact exclusions before limit. #1862 21/25 Integration CI; not accepted. |
| Sustained baseline and plan modes | [#1852](https://github.com/calex794/tor/pull/1852), [#1853](https://github.com/calex794/tor/pull/1853), [#1855](https://github.com/calex794/tor/pull/1855) 7eeee85e | FLOW contention matters; generic plan degrades, global force_custom_plan is not a solution. #1855 66 paired cases/1782 explains, SQL parity. |
| Bounded hydration M2 | [#1856](https://github.com/calex794/tor/pull/1856) 4fd7a6bf | Mixed 1M gains in tested ABBA, strict HTTP still failed. Port exact tested query shape with current visibility/metadata, rerun paired HTTP; not full capacity. |
| Separate FLOW pool | [#1858](https://github.com/calex794/tor/pull/1858) 5c07001d | Shared3 vs split2+1 failed strict HTTP; do not repeat same topology expecting a different result. |
| Keyed FLOW register | [#1864](https://github.com/calex794/tor/pull/1864), [#1868](https://github.com/calex794/tor/pull/1868) 992c1f3c [Integration](https://github.com/calex794/tor/actions/runs/49332799107) | 1M batch64 median 404.579 to 3.084ms isolated; clean candidate 25/25 Integration and all four workflows passed; open. Sync/review and integrate without changing proof contract. TTL/cap/expiry under sustained full coverage remain distinct. |
| Exact journal | [#1857](https://github.com/calex794/tor/pull/1857), [#1863](https://github.com/calex794/tor/pull/1863) 2cd03b8a, [#1866](https://github.com/calex794/tor/pull/1866) 10d4c6c8 | 40 paired parity/26 bounded probes; D2 single update 180.438 to 0.379ms SQL, 41675 to 12 shared buffers; retention max64 revisions/1024 keys or barrier, transactional/rollback parity. Logical cap not physical MVCC guarantee. |
| Compact flat blocks | [#1879](https://github.com/calex794/tor/pull/1879) 908016af [CI](https://github.com/calex794/tor/actions/runs/49339977337) | 576 updates, 4326 selection comparisons, 40 actual PG scenarios; 1M final 56,724,736 estimated bytes. Promoted in #1885/#1890, integrated CI not passed. |
| Matras persistent directory/grouped updates | [#1880](https://github.com/calex794/tor/pull/1880), [#1881](https://github.com/calex794/tor/pull/1881), [#1882](https://github.com/calex794/tor/pull/1882), [#1883](https://github.com/calex794/tor/pull/1883), [#1886](https://github.com/calex794/tor/pull/1886) 716ea4f7 | Specialized CI success for grouped/fused; not runtime. Sequential scattered edits regressed in #1880; use grouped path. |
| Actual isolated RSS | [#1887](https://github.com/calex794/tor/pull/1887) 489377b1 [CI](https://github.com/calex794/tor/actions/runs/49353434645) | 60 processes across 2 scales, 5 arms, 2 profiles, 3 repeats; 1M all-basic median update-phase peak RSS dense 139508 KiB, flat 94452, normal 101908, packed 88612, fused 81468. Cold sampled HWM fused 113980 KiB; not full server RSS. Reuse this evidence; do not rerun equivalent isolated test merely because cap changed. |
| Matras + actual PG journal | [#1888](https://github.com/calex794/tor/pull/1888) 37abb693 [CI](https://github.com/calex794/tor/actions/runs/49355352375) | Both targeted jobs success, 40 actual scenarios. 1M single-key token 3730us + plan400us + delta918us + fused5148ns; full SQL1602719us. Final estimated 61,223,368 bytes, full pair ~122,447,000 bytes. Better update path, but flat #1879 logical estimate smaller; not universally superior. Port as measured alternative after unified correctness, not a fresh prototype. |
| Production publication candidate | [#1877](https://github.com/calex794/tor/pull/1877), [#1885](https://github.com/calex794/tor/pull/1885) | Singleflight and short atomic state lock, live RR authority, capped generations. Stacked draft, not accepted. Known E1 FK inversion remains. |
| Unified candidate | [#1890](https://github.com/calex794/tor/pull/1890) 3fb8a94c | Shared allocator, complete raw match/exclusion sets up to4096; unsupported/overflow exact SQL. 128 MiB approved per-generation estimate; row cap1,001,000 unchanged. Integration preflight failed rustfmt (20 hunks); Repository rules 2 failures from missing PG dispatch count update. Repairs applied subsequently, pending new exact-head CI. |

## Next gates, in order

1. U02: finish #1890 mandatory integration (no fallback hiding parity failures), fix inherited #1862 failures, port runtime concurrency/retained generation and role/migration checks, close FK inversion, rebase to actual main. Only one serving contract.
2. U03: common topics hit 4096 raw match cap; first measure exact full HOME-05F4 candidate SQL with current GIN versus ID-range driver versus ordered per-term postings. Preserve filters and rotation before limits, exact final row multiset. No production table until paired evidence and write/memory costs are assessed. Subsequent in-memory sorted postings/bitmap tests may reuse #1888's generation machinery. Taxonomy edits require atomic source invalidation; current numeric journal alone is insufficient.
3. U04: integrate tested Matras alternative and M2 hydration/clean FLOW registration, retain reference paths for A/B; no wholesale import of diagnostic code. Measure common and rare topics, exclusions, both generations, actual RSS including capture/build and concurrent requests; 128 MiB is a logical generation budget, not process RSS or allocation target.
4. U05: existing 100k/1M mixed HTTP harness, full FLOW coverage >15min and 100 RPS target, no cap saturation masked as success. Measure full pages, p95/p99, fallback reason/rate, pool wait, CPU, RSS, actual pending/active requests, memory per in-flight request, writes/refresh progress, ACL/campaign exactness, load generator drops. No deployment until acceptance.
5. U06: product quality distinct from performance: aggregate reading starts/continuation, coverage, exposure and diversity; validate reference/neutral baseline, only approved privacy policy. Do not use a ranking-score proxy as revenue evidence.

## External references already reviewed

- PostgreSQL GIN: https://habr.com/ru/companies/postgrespro/articles/340978/
- PostgreSQL index ordering: https://www.postgresql.org/docs/18/indexes-ordering.html
- Inverted lists: https://habr.com/ru/articles/545634/
- Matras/Small: https://habr.com/ru/companies/vk/articles/525484/
- Roaring sets: https://habr.com/ru/companies/sportmaster_lab/articles/1078770/
- Existing plan and contention register: #1855 tests/load/home_rank_sustained/HYPOTHESES.md.

No main/VPS changes or activation. Keep historical experiment thresholds intact. This is a selective register of the directly relevant evidence, not an exhaustive audit of the entire project.

## Current work — U02/U03, 2026-12-14

- #1890: applied all 20 exact rustfmt hunks from job 151916968314. Rules job 151916750831 ran 1188 tests, two failed solely on dispatch counts (59 vs 58 commerce, 176 vs 175 total). Updated the count and timing expectations, asserted exact single invocation/order of home_rank_pg_, and added a fail-fast regression. New CI not yet accepted.
- [#1891 — U03-H01](https://github.com/calex794/tor/pull/1891), head 4f3bd468: 11 cases per scale and 330 planned EXPLAINs comparing original exact HOME-05F4, range-driven acquisition, and ordered relational postings; projection bytes/build time and exact whole-candidate row parity. Separate evidence-only branch based on #1862, never merge; no dependency on #1890 Rust compile. Pending actual CI. Existing GIN and ordered-list lessons reused; no repeated Matras/RSS microbenchmark.
