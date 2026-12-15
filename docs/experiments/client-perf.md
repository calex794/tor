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
