# PAID E2E: remove repeated wall-clock waits, not rights tests

Baseline: main 4d0a8069, run 50517495559, paid job 155875552352:
763.2 s wall, 551.66 s main paid_grants_s3_pg suite, natural SIGKILL recovery
120.646 s, S034 real rate-window wait 58.083 + 58.073 s. Goal: about 510 s
ordinary paid job; measure exact head on comparable runner/cache, not assumed PASS.

Full: main, manual, explicit 100k, coverage, DROP-U scale, unknown or sensitive
diffs. Keep real 120s lease expiry and S034 real 403 after the quota clears.
Quick: reviewed unrelated PR paths, or an exact test-only benchmark allowlist.
Still run actual PG18/MinIO/Chromium, both buyers/viewports, exact text/image
grant, immutable purchase, double-submit, refund revocation, alternate routes,
author/scheduled cases and actual abrupt SIGKILL. Witness the live unchanged
lease, then explicitly advance the test-only lease deadline and check recovery,
new epoch, durable receipt, two openings, original content and no double writes.
The separate real grant router uses the same production handler/config/PG rights
with fresh per-actor limiter state; require successful grant on both endpoints
before revoke, then exact empty no-store 403 for both after revoke. No change to
production limiter, leases, real S3 expiry, production code, SQL schema or data.
The full profile retains all natural real-time checks; the quick receipt has
a distinct suffix and cannot satisfy full or selector-fallback acceptance.

This is a candidate, not an accepted performance result. Benchmark the quick
profile and full manual profile on the same candidate SHA before merge. Compare
total job seconds, S034 seconds, crash recovery seconds and exact proof receipts.
Do not add runners or change other lanes. No deployment.

## First real quick witness (run 50531424017)

S034 Chromium: 8.559s vs 123.247s, four exact denials, zero quota retries.
Real SIGKILL with controlled expiry: 15.693s vs 120.646s.
The overall run failed on the existing primary buyer's final refund grant:
429 instead of 403 after the faster browser phase no longer filled the idle
window. This is not a successful paid lane or an accepted speedup.
Isolate the primary buyer's final phase as well, retaining the exact original
purchase, session, book hold, refund fact and private library/reader assertions.
On the fresh production grant router require V1 success before hold, 403 while
held, V1 success after hold removal, and an empty no-store 403 after revocation.
Require the primary refund proof in both profiles.
