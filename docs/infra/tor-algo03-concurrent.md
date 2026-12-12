# TOR-ALGO-03 — concurrent final evidence (do not merge)

Round 2 exact #1798, artifact 16619449256 ZIP SHA256
4f913d2415a4d07091308e9e65ceadd06025b18ac25c1014dda173258dd7b07a:
2232 executions, 2112 ordered matches, zero errors. A4 wins 28/30 medians;
worst observed timing A0 292.265, A1 71.005, A2 324.475, A4 22.881 ms.
Mixed1m guest chapter A0/A1/A2/A4 medians 286.889/67.780/321.207/21.578.
A2 rejected 8,985,008 intermediate pairs; A4 eliminates that join.
A4 production candidate #1799, A1 #1794 remains fallback.
No more exploratory algorithms in this lane.

## Final comparison
Reuse exact round-2 manifest, real migrations, synthetic fixtures and independent
ordered oracle. A0/A1/A4 only. 100k duplicate-heavy, 100k mixed, 1M mixed
(10k campaigns/3k unique per slot). 1/8/24 persistent concurrent connections;
each makes 24 requests across eight fixed mixed guest, member, pro and revoked
session cases on the four slots, one read-only repeatable-read transaction per
request and exact current rotation bucket. Same fixture per variant, rotate
run order, prepare before barrier, use auto plan cache with varied binds.
7128 normal-mode executions planned; additionally 384 executions at 1M/8
connections comparing A1/A4 with explicitly forced generic plans, reported
separately as sensitivity (not a production setting). Verify actual generic
and custom execution counts. Record every error and mismatch; no retries.
The baseline/fallback may time out under load; any A4 timeout, unexpected
SQLSTATE or any successful result differing from oracle fails the gate.
Keep original 750/75ms. Report client statement timing, separate failure counts,
successful throughput including transaction overhead; median/max and descriptive
p95/p99 only with adequate successful sample counts. No production QPS claim:
this is closed-loop SQL on a synthetic 4-vCPU-class CI runner, not HTTP load,
write contention, cold cache, a large user population or SQLx pool behavior.

The additional diagnostic-only job is intentionally outside ci-required.
Do not merge or weaken architecture gates; normal #1799 functional CI stays
separate. No production data, schema/runtime changes, migrations on live
systems, deployment, external services, or raw server logs.
