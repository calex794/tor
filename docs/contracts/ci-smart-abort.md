# CI Smart Abort — pilot 01

Only the ordinary PR paid-private-e2e (paid) acceptance step is supervised. All jobs
retain the original parallel start and required evidence. Setup and post-job
cleanup remain unchanged. The free and import lanes are not interrupted.

The supervisor reads the current run/attempt Jobs API every 20 seconds (a
5-second HTTP timeout). A completed failure/timeout in migrations or crypto,
or failures in three distinct watched mandatory suites, triggers termination.
Multiple children of one matrix count as one suite. The canonical job mapping
comes from ci_test_map.py. Skipped, cancelled, unknown and in-progress jobs
do not trigger termination. Incomplete inventories or API failures leave the
test running. The pilot has only actions:read, and the token is not passed to
the test process environment. No cancellation or mutation API is used.

Termination sends TERM and then KILL to the acceptance process group, returns
75 and preserves a red job. Runner cleanup owns detached/external services.
The required gate and exact-SHA receipts are unchanged.

Push, nightly, manual dispatch, full 100k PRs, coverage and explicit DROP-U
scale branches bypass supervision. An ordinary PR with the ci-diagnostics
branch-name segment also bypasses it. Offline tests cover policy, scope,
network failure, real exit status, token removal and process-group termination.

Measure TOR_CI_SMART_ABORT_STOP elapsed_s, job duration, runner-minutes and
successful/failed CI latency against similar prior runs. Do not expand the
pilot or claim savings until actual Actions evidence is available.
