# CI Smart Abort — pilot 03

Only ordinary PR paid-private-e2e (paid), sealed-remote-copy,
purchased-v1-recovery and s3-cover-build expensive acceptance steps are supervised. All jobs
retain the original parallel start and required evidence. Recovery supervision
covers database preparation, MinIO setup, compilation and the final restore
checks. S3 cover supervision wraps the nine shared MinIO/PostgreSQL steps,
combined feature Clippy and the exact production build/startup step. Cleanup,
diagnostic steps and free/import lanes remain unchanged.

The supervisor reads the current run/attempt Jobs API every 20 seconds for
Paid E2E and every 30 seconds for recovery and S3 cover (5-second HTTP timeout, 60-second
backoff on API errors). A completed failure/timeout in migrations or crypto,
or failures in three distinct watched mandatory suites, triggers termination.
Multiple children of one matrix count as one suite. The canonical job mapping
comes from ci_test_map.py. Supervised suites cannot trigger each other;
cover_s3 is excluded from independent failure evidence.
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

Pilot 02 live positive evidence: run 50506200192, 25/25 jobs passed,
with all three supervised targets completing their original acceptance.
Isolated live negative witness: run 50507934575, actual migrations job failed,
controller stopped the test process and stubborn descendant, exit 75, 0.360s.
This witness is on a test-only branch and does not change required CI.

Measure TOR_CI_SMART_ABORT_STOP elapsed_s, job duration, runner-minutes and
successful/failed CI latency against similar prior runs. Real workload savings
and the final four-target successful integration run remain to be verified.
