# CI Smart Abort — pilot 02

Only ordinary PR paid-private-e2e (paid), sealed-remote-copy and
purchased-v1-recovery expensive acceptance steps are supervised. All jobs
retain the original parallel start and required evidence. Recovery supervision
covers database preparation, MinIO setup, compilation and the final restore
checks. Cleanup, diagnostic steps, free/import lanes and S3 cover composite
action remain unchanged.

The supervisor reads the current run/attempt Jobs API every 20 seconds for
Paid E2E and every 30 seconds for recovery (5-second HTTP timeout, 60-second
backoff on API errors). A completed failure/timeout in migrations or crypto,
or failures in three distinct watched mandatory suites, triggers termination.
Multiple children of one matrix count as one suite. The canonical job mapping
comes from ci_test_map.py. Supervised suites cannot trigger each other.
Skipped, cancelled, unknown and in-progress jobs do not trigger termination.
Incomplete inventories or API failures leave the test running. The pilot has
only actions:read and the token is not passed to the test process environment.
No cancellation or mutation API is used.

Termination sends TERM and then KILL to the acceptance process group, returns
75 and preserves a red job. Runner cleanup owns detached/external services.
The required gate and exact-SHA receipts are unchanged. Recovery uses the
original bash -e command semantics, receipt steps and unconditional key cleanup.

Push, nightly, manual dispatch, full 100k PRs, coverage and explicit DROP-U
scale branches bypass supervision. An ordinary PR with the ci-diagnostics
branch-name segment also bypasses it. Offline tests cover policy, scope,
network failure/backoff, real exit status, token removal and process-group
termination.

Pilot 01 live evidence: run 50502935237, all 25 jobs passed; the paid
controller remained active through a 13-minute successful acceptance step.
The historical failed runs 50453779208 and 50488721996 both had already
crossed the abort threshold when their 10m11s and 14m44s paid acceptance
steps began. This is a retrospective counterfactual, not measured savings.

Measure TOR_CI_SMART_ABORT_STOP elapsed_s, job duration, runner-minutes and
successful/failed CI latency against similar prior runs. Real early-stop
evidence in a failed Actions run remains necessary before declaring savings
or extending the mechanism to further jobs.
