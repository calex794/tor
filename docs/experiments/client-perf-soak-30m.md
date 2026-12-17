# CLIENT-PERF-SOAK: real headed Chromium evidence

## Accepted observation

- Run: https://github.com/calex794/tor/actions/runs/49952282481
- Exact SHA: b3dc1ed1c3ce4052783fd74ca43da0eaa34d47a4
- Evidence artifact: https://github.com/calex794/tor/actions/runs/49952282481/artifacts/17074400719 (expires according to CI retention).
- Chromium 141.0.7390.37, Playwright 1.56.1, Ubuntu 24 runner (image version 20261129.29.1), x64, 4 logical CPUs, 16,464,269,312 bytes RAM.
- The previous two headed visibility attempts failed; disabling focus emulation on an additional CDP session was insufficient. A process-local adapter to the pinned original driver transport intercepted 23 requests. Actual Page Visibility values confirmed one foreground and 19 hidden tabs in one browser window before and after the full 30-minute interval and after switching to the first tab.
- Read 100 distinct chapters, 20,000 characters each. All 11 checkpoints, both history transitions restored via BFCache, 10,000 private TOC rows visited on desktop/mobile and 10 integrated acceptance reports passed. The two jobs completed successfully.
- The original main post-merge integration run 49952039863 completed 25/25.

## Measurements (MiB = bytes / 1,048,576)

| Checkpoint | Renderer PSS MiB | Sum of measured Chromium-process PSS MiB |
| --- | ---: | ---: |
| 1 tab | 89.57 | 348.78 |
| 5 tabs | 208.84 | 466.62 |
| 10 tabs | 320.59 | 584.19 |
| 20 tabs, before idle | 529.47 | 802.04 |
| 20 tabs, 30 min idle | 441.40 | 691.93 |
| One remaining tab after closing 19 | 88.38 | 372.51 |

Renderer PSS after closing fell 79.98% relative to the end of idle.
All measured Chromium-process PSS fell 46.16%. Renderer count fell from 21 to 2.
Thirty actual CPU interval samples totalled 2.23 CPU-seconds across matched
processes (0.86 renderer, 1.05 browser, 0.32 other). Approximately 0.124%
of a single logical CPU on average; not physical power or battery measurements.
PSS and summed matched-process CPU deltas are not total host memory or energy.

| Reading checkpoint | JS Heap bytes (forced GC) | CDP DOM nodes |
| --- | ---: | ---: |
| 1 | 1461260 | 974 |
| 10 | 4616300 | 6846 |
| 20 | 4599656 | 6846 |
| 100 | 4600744 | 6848 |

After closing 19 tabs, the remaining page had 1514036 bytes JS heap, one
document and 974 DOM nodes. At 10-30 minutes idle renderer PSS was approximately
440-442 MiB. No growing memory trend was observed in this run.

## Scope and next steps

The headed scenario uses ordinary browser background throttling. Its local
adapter depends on pinned Playwright internal API and fails closed on version
changes. It does not modify dependencies on disk or production code. Preserve
the existing workflow_dispatch headed profiles; the special evidence branch's
push trigger is deliberately not merged into main. Normal CI stays short.

One successful run is not a calibrated cross-run regression threshold or a
guarantee of no leaks. Repeat the same headed workload on the new main, retain
runner metadata, compare warmed heap slope, renderer and summed PSS, idle CPU
and post-close recovery. Do not mix guest text-only pages with the separate
rich authenticated WebP workload or claim a before/after improvement without
equivalent baseline evidence. No VPS changes.
