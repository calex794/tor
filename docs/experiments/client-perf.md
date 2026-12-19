# CLIENT-PERF: browser evidence and acceptance (H-02/H-05/H-11)
 
The old tests verify browser behavior but do not quantify reader memory, client CPU and network resources. This first change adds report-only measurements, without modifying rendering, delivery, access, analytics or storage contracts. The automatic integration reader job and manual reader workflow run on the same disposable real PostgreSQL server. The paid smoke additionally measures the real WebCrypto/DOM runtime with its existing mocked grant/S3 response; this is not a real paid PG/S3 benchmark.

## Reproduction
- Existing reader workflow starts the seeded app at 127.0.0.1:3098.
- Run `node --test tools/client_perf_metrics.test.cjs`, then `TOR_CLIENT_PERF_DIR=client-perf-report node tools/client_perf_browser.cjs`.
- On the same isolated fixture, set `TOR_CLIENT_PERF_PROFILE=extended` for five samples per route, 100 book/reader cycles and 1/5/10/20 tabs. Set `TOR_CLIENT_PERF_SOAK_MS=3600000` for an optional one-hour observation on a manually running fixture (not the normal CI timeout). Never run against production.
- Compare matching commit, Chromium, fixture, runner, viewport and profile; use medians and dispersion, distinguish new-context from same-context repeat. JSON artifacts are the raw samples; no timing threshold yet.

## Evidence semantics
- CDP heap (including optional backing storage) is not renderer RSS. Linux smaps_rollup RSS/PSS is process-group aggregate; RSS may double-count shared pages. Null means missing process coverage, not zero. Multiple tabs may share a renderer.
- CDP DOM counters include documents, nodes and listeners, whereas elements is a live document count; forced GC samples are separately labeled. Detached-node leaks require separate heap investigation.
- CDP cumulative time counters are not isolated navigation duration. Compare deltas only within a target/document with a known baseline. The network counter records CDP encoded bytes; resource timing reports visible transfer/encoded/decoded sizes, zero may mean cache or unavailable timing. Never record URLs, response payloads, DOM text, storage or keys.
- LCP/CLS are lab checkpoints, not full-lifecycle field metrics. Max observed Event Timing duration is NOT INP. Image pixels are a workload proxy, not actual GPU/decoded memory. Headless visibility does not prove a real OS background tab.
- The current real PG fixture has only a small catalog and chapter. Repeated navigation is not 100 distinct chapters. A denied paid page is not paid reading; the paid mock has tiny text only. Large chapters, illustrated assets, rich catalogs, auth/paid PG/S3 and long-duration energy measurements need dedicated fixtures before claims.

## Remaining work / evidence gates
| ID | Next evidence and candidate | Acceptance before production change |
|---|---|---|
| 01 | Baseline, real PG routes + existing paid mock | Collect report from CI; reject missing evidence; establish stable runner medians |
| 02 | Split global CSS/JS by route; retain cascade, theme and cache | Cold/warm A/B, exact route and visual parity, no new blocking downloads |
| 03 | Text rendering: measure allocations, Range/layout, decode/decompress | Real free/paid version parity, UTF-16 progress, XSS and tamper denial |
| 04 | TOC: 100/1k/5k/10k chapter fixtures, bounded DOM window | Cursor/revision ordering, no missing/duplicate rows, focus, scroll anchoring, no ACL changes |
| 05 | 1/12/64 images of known dimensions; decoded pixel budget, cancellation | Real free/paid S3, no storage/URL leaks, preserve quality/aspect, revocation and retries |
| 06 | Rich HOME, cards/cover sizes, hidden shelves and observations | Compare identical recommendation output, FLOW impressions/clicks unchanged |
| 07 | Active/hidden tabs over 30/60 min; CPU wakeups and timer cancellation | No lost progress, missed analytics or background retries; true foreground visibility on headed runner |
| 08 | 100 distinct chapter transitions, back/forward, restore, GC and retained objects | No monotonic retained growth beyond calibrated tolerance; no plaintext in BFCache |
| 09 | 1/5/10/20 tabs on controlled desktop/mobile hardware | Group RSS/PSS and CPU, no false per-tab attribution; preserve session isolation |
| 10 | Versioned baseline plus regression budgets | Separate deterministic bounds from noisy timing; report and review on matched runner before gating |

No deployment or production telemetry is authorized by this benchmark. No arbitrary performance gain or completed phase is claimed before measured evidence.

## CLIENT-PERF-01 accepted baseline
PR #1899 passed 25/25 integration jobs and the rules/fallback workflows, merged as 42e7102f543e200c1ae620615ed9ff6028b5615e. Run 49433415819, artifact 16832376882. Desktop first sample CDP encoded bytes (cold/repeat): home 418979/22737, catalog 408567/17274, book 400797/18317, free chapter 474503/23833, paywall 397200/14720, comments 395554/16131. These are isolated small-fixture observations, not production bandwidth or medians. Warm DOM/heap include potentially retained previous documents; no leak conclusion without GC/retained-object evidence.

## CLIENT-PERF-02a asset experiment
Run `node --test tools/client_perf_assets_ab.test.cjs` and `TOR_CLIENT_PERF_DIR=client-perf-report node tools/client_perf_assets_ab.cjs` with the same disposable real-PG reader server. The two arms intercept only the actual newboo.css URL, validate its body against the exact current Rust assembly order, and serve either original or candidate (omitting admin-reports, author-layers and cover-picker). Both use the same intervention. No production delivery or cache policy changes.
 
- Six guest routes × desktop/mobile × light/dark = 24 paired page loads; home auth dialog and free-reader TOC receive additional checkpoints.
- Compare live element counts, hashes of selected computed styles/geometry/pseudo-elements, and screenshot hashes; collect CSS and JS source coverage (UTF-16 units, not wire bytes) including interactive states.
- Raw, gzip and Brotli sizes are local compression estimates of the bundle, not production transfer measurements. Browser interception disables HTTP cache in both arms. No warm-cache, runtime speed or full visual/functional parity claim from these tests alone.
- Report all mismatches and used omitted ranges. Missing or invalid evidence fails CI; a mismatch is a valid negative experiment. If candidate appears safe, implement route-aware production delivery in a separate PR, validate authenticated readers, author/admin/private routes and the full visual suite, then compare actual cold/warm network and process memory.
- JSON and CI summary are fixture evidence only: no CSS/JS contents, raw HTML, screenshots, signed URLs or keys are stored in the experiment artifact.

## CLIENT-PERF-02a result
PR #1900 (run 49440570326, artifact 16833084455): 25/25 jobs passed. Original/candidate raw 249124/222300 B; gzip 44271/39981 B; Brotli 34897/31691 B. All 32 element and selected style/geometry comparisons matched, screenshots 27/32; omitted CSS coverage zero in tested states. This is negative/inconclusive for full visual parity. A ~3 KiB Brotli saving does not justify changing public stylesheet delivery before higher-impact work. Defer production CSS split and investigate visual differences later; no claimed speedup.

## CLIENT-PERF-03 / 04a free reader
Real isolated PostgreSQL fixtures contain 100/1,000/5,000/10,000 visible chapters plus a draft each; current chapter lengths 1k/10k/25k/50k Unicode chars, within existing 50k limit. Real SSR and API, not intercepted/mocked. Scroll from current chapter to final chapter, reverse to first, revisit forward, close and reopen; assert every visible chapter visited, no duplicate/gap/draft, correct paid links, maximum 339 live TOC rows. Keep cursor revision prefixes and variable-height scroll anchoring; abort on dismissal and release expanded windows. The free TOC now retains only an overlapping window, so its scrollbar represents the loaded window, not the entire book; total count remains visible. Reopening an expanded window recenters on the current chapter (as existing UI intended). This trades additional metadata requests on reversing direction for bounded DOM; no server permissions or cache policy change. Paid/archived TOCs are not modified. CDP snapshots record long SSR chapter and window memory; no claim about paid/S3 text, actual process savings, or all optimization stages before CI.

### First scale run correction
Run 49552189768: 23/25 jobs succeeded; reader-browser failed before scale seeding because the restricted application role has no TEMP privilege, and the required gate correctly failed. Use statement-local VALUES CTEs instead of temp DDL, trim generated chapter titles to satisfy the frozen schema, verify exact seed lengths under the same role, and keep the existing permissions unchanged. Await the actual scale run before claiming acceptance.

## Integrated acceptance (2026-12-15)

Merged #1906 a0ba185d, #1911 49e6342f, #1913 3b1712a3, #1917 cde6e669, #1918 c2d89763 after 25/25 Integration CI for each. The combined main retains all original browser commands; integrated post-merge run still needs confirmation. Earlier statements about the small-only fixture or unchanged private TOC are historical.

| Evidence | Source | Observed |
|---|---|---|
| Real free TOC | 49570174649 / 16898180418 | 100/1k/5k/10k complete; max 339 |
| Paid rasters | 49571164062 / 16897302293 | 5 cases, max 32 MiPixels / 16 MiB Blob / 12 URLs; 0 live after hide |
| Private TOC | 49603550425 / 16912116369 | 4 synthetic 1k sweeps, max 340 |
| Free rasters | 49604332666 / 16910924951 | 4 synthetic cases; max 12 references, 32 MiPixels; 0 src after hide |
| Session | 49604977666 / 16913521182 | 1k books, 100 distinct chapters, 1/5/10/20 tabs |

The session run on one headless runner: HOME 61 unique cards, 52 fixture cards, 0 cover images; heap 2317696/2307588 B desktop/mobile. GC heap chapter 1/100 1364516/1391952 B, DOM 974/980. Renderer PSS 67990528/174547968/285024256/494960640 B at 1/5/10/20 tabs; RSS 121573376/609464320/1221545984/2446073856 B. Idle 5s, all tabs visible, renderer CPU delta 0.03s, no BFCache restore in observed history. These are one-run reference observations, not calibrated memory or latency thresholds. No production RSS gain has been measured.

### CLIENT-PERF-10 gate and manual profile

`node --test tools/client_perf_acceptance.test.cjs`; after all existing probes run, `TOR_CLIENT_PERF_DIR=client-perf-report node tools/client_perf_acceptance.cjs` validates ten exact report identities and same commit, complete matrices, actual evidence, deterministic TOC/raster caps, cleanup, 100 distinct chapter checkpoints, history witnesses, 20-tab/close and renderer PSS coverage. Unit tests deliberately corrupt identities, counts, limits, GC, denial, and background witnesses. A/B visual differences remain valid negative evidence. Archive the resulting acceptance.json with runner identity, browser versions and numeric diagnostic summaries. No timing, general heap, PSS or CPU threshold is imposed on the basis of one run.

Manual `TOR PostgreSQL reader browser` workflow offers ci, headed-smoke, headed-30m and headed-60m. Headed profiles run the synthetic private TOC at 10k, install full Chromium, run the session fixture under Xvfb with normal browser background throttling, and require a real document-hidden witness before and after the idle interval. The automatic integration profile remains short and headless. These jobs are isolated, do not deploy, and must actually finish before any headed/long-soak claim.

Remaining evidence limits: large real paid/archive PG cases, large real S3 multi-image cases, personalized HOME with real covers and FLOW events, real paid/archived BFCache lifecycle, repeated matched runner observations and calibrated statistical budgets. Do not equate synthetic fixtures with those cases; do not rewrite the reader or bundle merely because this work exists.

### Combined gate result and wrapper parity correction
Run 49621925281 (artifact 16921176914) completed all 25 integration jobs and the ten-report gate. Runner Chromium 141.0.7390.37; 100 distinct chapters, heap first/last 1355692/1391036 B; renderer PSS at 1/5/10/20 tabs 70168576/176221184/287120384/497898496 B. Repository rules correctly rejected divergent manual and automatic reader job bodies. Keep the same job definition in both workflows, with a default ci profile when the dispatch input is absent. Only the manual wrapper declares the headed choices. No architecture guard exceptions. BR-060 real archive #1923 merged 7de632f1: both desktop and mobile 1000/1000 pinned chapters, max 340 rows, 20 pages per sweep (run 49622306574). Repeat all checks on combined SHA; headed results still outstanding.
