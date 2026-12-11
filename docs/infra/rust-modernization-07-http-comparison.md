# RUST-MODERN-07 — final isolated HTTP comparison

## Evidence and scope

Evidence-only PR #1712, head c63e3963aa99908133e5a7d4f73ee79aeebebce4.
Run 48438810505: both jobs SUCCESS; final comparison artifact 16351194718.
All 27 measured stages PASS, 101268 HTTP requests, zero HTTP errors,
zero failed response checks and zero dropped iterations. These counts
exclude warmups and the separate existing load job.

Three locked default-feature release builds under Rust 1.100.1,
on the same Ubuntu runner (4 logical CPUs, Xeon Platinum 8573C),
disposable PostgreSQL 18 with 10000 books, frozen mixed public GET
workload blob 9c10631cbe95e0dfcbf6731845abce1cb41ea45a.
All 316 migration directory entries match across the snapshots.
Reset the fixture by cloning a template before every trial.
Three rotated orders, 10s warmup, 30s at each target 25/100/250 RPS.

| Variant | Exact source SHA | Binary bytes |
|---|---|---:|
| baseline | 8f07eac5a183967645e4f59e5979b89cea8a864c | 54058032 |
| memory | ff3ccbe76ae85a9a86ceee1b7ccc389d24f53006 | 53952880 |
| current | 5aca9ad8541b4bd38d31e134456ba1e45068da8e | 53987888 |

## Measured results

Each row is the arithmetic mean of three trial-level metrics, not
a quantile pooled over individual requests. Latencies are milliseconds.
CPU is mean process percent from pidstat, where 100% is one logical
CPU; RSS is mean sampled process resident memory in MiB (KiB/1024).
Thirty process samples per stage, equal weight per trial.

| Target RPS | Variant | Actual RPS | p50 ms | p95 ms | p99 ms | CPU % | RSS MiB |
|---:|---|---:|---:|---:|---:|---:|---:|
| 25 | baseline | 25.0199 | 2.5419 | 6.8775 | 7.1102 | 2.1222 | 26.4767 |
| 25 | memory | 25.0205 | 2.4604 | 6.8782 | 7.1521 | 1.9774 | 26.0550 |
| 25 | current | 25.0190 | 2.4708 | 6.8917 | 7.0386 | 2.0000 | 26.3248 |
| 100 | baseline | 100.0118 | 2.1618 | 6.6442 | 6.8242 | 6.8111 | 27.3767 |
| 100 | memory | 100.0214 | 2.0825 | 6.6185 | 6.8001 | 6.4216 | 26.9630 |
| 100 | current | 100.0150 | 2.0867 | 6.6179 | 6.7722 | 6.4556 | 27.2356 |
| 250 | baseline | 249.9973 | 1.9223 | 7.0934 | 8.1076 | 14.7523 | 29.5609 |
| 250 | memory | 249.9996 | 1.8988 | 7.0520 | 8.0376 | 14.4889 | 29.3728 |
| 250 | current | 250.0024 | 1.8793 | 7.0453 | 8.0244 | 14.3333 | 29.4639 |

At 250 RPS, individual trial p95 values:
baseline 7.103/7.130/7.047 ms;
memory 7.078/7.026/7.051 ms;
current 7.030/7.054/7.051 ms.
Individual trial mean CPU values:
baseline 14.700/14.962/14.595%;
memory 14.533/14.500/14.433%;
current 14.333/14.433/14.233%.
Individual trial mean RSS:
baseline 29.643/29.747/29.293 MiB;
memory 29.326/29.201/29.591 MiB;
current 29.687/29.311/29.394 MiB.

Mean route-specific p95 at 250 RPS:

| Route | Baseline ms | Memory ms | Current ms |
|---|---:|---:|---:|
| home | 2.2042 | 2.1740 | 2.1709 |
| catalog | 1.8615 | 1.8249 | 1.8120 |
| catalog_api | 0.9810 | 0.9740 | 0.9624 |
| search | 8.0693 | 8.0173 | 8.0065 |
| book | 2.2898 | 2.2459 | 2.2316 |
| reader | 3.8368 | 3.7905 | 3.7370 |
| toc | 1.1163 | 1.0941 | 1.0542 |

## Interpretation

Current vs baseline at 250 RPS: mean trial p50 -2.24%, p95 -0.68%,
p99 -1.03%, CPU -2.84%, RSS -0.33%; binary bytes -0.13%.
At 100 RPS, mean CPU -5.22%; at 25 RPS, mean CPU -5.76%, but
low utilization and scheduler granularity limit interpretation.
The p95 at 25 RPS is marginally higher (+0.21%).
The three samples and overlapping observed latency/RSS ranges do not
establish statistical significance or a broad speedup. Fixed offered
rate does not measure maximum capacity. The current snapshot includes
intervening changes, so do not attribute every difference to memory
or numeric safety. No claim about allocator counts, authenticated
writes, private S3, or real production/VPS resource use. This
is a default-feature, isolated local public GET comparison.
Build wall times 5:54.45, 3:54.27, 3:07.51 are not comparable
as clean builds, since a shared Cargo target directory was reused.

The final memory checkpoint reduced compiler diagnostics 333 -> 69
(79.28%), not runtime latency by that percentage. Keep the intentional
68 ownership and one concurrent-test collection warnings.

## Follow-on

#1712 advisory run 48438810519, Production artifact 16351171262:
complete snapshot 5f9ae0a5d7a9158721a25dbff26bb1cd701078be,
21 members, 301 targets, cargo exit 0, 6421 unique diagnostics.
Groups: edition 0, resource 38, memory/work 69, numeric 415,
syntax/API 892, other 5007. The newer main dd457f2 contains the
two checked numeric test conversions from 07A; require fresh
audit before quoting 413 as confirmed on that newer source.

Start syntax/API review from the smallest groups:
collapsible_else_if 1, elidable_lifetime_names 3,
manual_is_variant_and 5, option_if_let_else 60, map_unwrap_or 77,
redundant_closure_for_method_calls 79, manual_let_else 138,
missing_const_for_fn 529. No collapsible_if in the reviewed snapshot.
Recheck actual source coordinates; preserve error and lifetime
semantics, public API/MSRV, async/trait compatibility and all tests.
Do not promote stylistic suggestions to mandatory lints.

The temporary experiment workflow must not be merged. Keep this
document and exact evidence references instead. No deployment.
