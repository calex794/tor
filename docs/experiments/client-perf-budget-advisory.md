# CLIENT-PERF: provisional headed resource budgets

## Evidence

Two independent 30-minute headed Chromium runs passed both browser jobs and all
ten integrated reports. Both used Chromium 141.0.7390.37, Ubuntu24 runner image
20261129.29.1, x64, four logical CPUs. Kernel and available RAM differ slightly.
Reference runs:
- [49952282481](https://github.com/calex794/tor/actions/runs/49952282481), artifact 17074400719, SHA b3dc1ed1c3ce4052783fd74ca43da0eaa34d47a4.
- [50055397329](https://github.com/calex794/tor/actions/runs/50055397329), artifact 17122170820, SHA 97b2dcb59483e17a69e969f65e5fe273818b4e2f.

| Metric | First | Repeat | Provisional ceiling |
|---|---:|---:|---:|
| Warmed peak JS heap, MiB | 4.402447 | 4.403545 | 6 |
| Warmed heap growth above chapter 10, MiB | 0 | 0 | 1 |
| Renderer PSS 20 tabs, MiB | 529.465820 | 528.601562 | 650 |
| Renderer PSS after 30 min, MiB | 441.401367 | 440.839844 | 550 |
| Measured Chromium total PSS after idle, MiB | 691.928711 | 692.076172 | 850 |
| Last ten idle samples renderer PSS range, MiB | 0.006836 | 0.003906 | 64 |
| Renderer PSS after closing 19 tabs, MiB | 88.382812 | 87.964844 | 125 |
| Fraction of idle renderer PSS retained | 0.200232 | 0.199539 | 0.30 |
| Remaining page JS heap, MiB | 1.443897 | 1.443867 | 2.5 |
| CPU seconds, all matched processes | 2.23 | 3.43 | 18 |
| CPU seconds, last ten idle intervals | 0.32 | 0.37 | 6 |

These ceilings are **engineering proposals**, not statistical quantiles or
mandatory CI gates. They leave room for runner noise; 18 CPU-seconds is an
approximate 1% single-logical-CPU budget over 30 minutes. Matched-process CPU
deltas omit unmatched process lifetimes; report process starts/exits separately.
PSS is for measured Chromium processes, not the entire host. The warmed heap
measurements are explicit GC diagnostics, not ordinary live heap guarantees.

## Usage

```sh
python3 tools/client_perf_regression.py tor-client-perf.zip
python3 tools/client_perf_regression.py tor-client-perf.zip --strict
```

The first command reports all eleven budgets without enforcing them. Invalid,
mixed-SHA or incomplete evidence fails. The explicitly selected strict mode
also fails on an exceeded ceiling or incompatible runner/browser profile.
It is intentionally not wired into the required workflow. A different browser
or runner image requires recalibration, not silent threshold relaxation.

Local verification on both actual downloaded CI artifacts: 11/11 within the
proposed budgets for each. Four additional in-memory mutation checks detect
heap growth, mixed SHAs, a different CPU count, and absence of hidden tabs.
The script does not read or mutate production data.

Promote only after more representative observations (at least five comparable
independent runs), including a repeat after dependency changes. Keep the
existing deterministic resource caps as mandatory; calibrate rich HOME
separately. Do not claim a site-wide pre/post improvement without equivalent
baseline measurements.
