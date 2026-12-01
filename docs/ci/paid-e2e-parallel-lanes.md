# I-07 / I-12: parallel paid E2E acceptance

Baseline main run 46714788004, job 142888920470: approximately 20m15s wall time, including 357.31s for the actual 100,000-chapter worker test, 164.96s for the purchased grant PG/MinIO/browser fixture, real 30s/90s URL expiry, and repeated Cargo feature builds.

The existing logical paid_e2e selection becomes a three-child fail-fast:false matrix in both the integration and manual workflow:

- paid: existing purchase, historical paid/Layer rights, WebCrypto and actual URL expiry, operator authorization, author edit and scheduled publication; keep short-lived grants next to their browser consumers.
- free: existing FREE snapshot, author and private historical Layer checks, inventory PostgreSQL and S3 checks.
- import: independent operator reconciliation fixture followed by the unchanged worker script (fresh tor_test DB, exact FREE feature set, fault tests and 100000 chapters); retain all six original foundation markers.

Every child has its own disposable PG18 and checksum-verified MinIO, unchanged service privileges and test arguments. Every successful child records an exact checkout SHA/lane receipt. Only import writes the original combined foundation receipt. The required gate demands all three distinct receipts, including the original six markers, and the release auditor requires all three Jobs API child names. No child is optional; missing/failed/skipped/old-SHA receipts fail closed. No deploy changes.

Keep per-lane cache keys and unique artifact names; the original paid screenshot artifact name remains unchanged. First-run cache warming, runner availability and extra total runner-minutes may limit wall-time gains. Target 8–11 minutes with concurrent warmed lanes; measure actual timings before claiming improvement. No business, DB schema, test TTL, test count, or production feature changes.

Baseline: https://github.com/calex794/tor/actions/runs/46714788004

## I-07 follow-up: reduce work, not coverage

Successful split run 46730708493: full workflow 13m15s, PAID 565s, FREE 539s, IMPORT 541s, REC13 current 422s, reader 405s, PG foundation 404s. The final gate waited 140s for a runner after the last child completed. FREE spent approximately 358s compiling test/dev targets, versus roughly 54s executing Rust tests. IMPORT still executes all 200 batches of 500 chapters; the real load test took 210.05s. PAID actual purchase test took 152.03s and the browser expiry phase approximately 92s.

Follow-up candidate: use the already established no-debug test/dev profiles, with a separate per-lane cache namespace (same optimization and assertion settings). Do not alter release build flags. Move independent paid author and private media checks into the signed-URL expiry wait only after the positive reader UI phase closes its HTTP server. The child process must pass both real expiry assertions before the lane receipt; a failed child, missing marker, timeout or failed author case blocks the gate, with cleanup. Keep the 100k actual worker path, every batch result and final independent counts. The proposed pool-based oracle was rejected after E0433: tor-web is explicitly forbidden from depending on sqlx, including dev-dependencies (tools/check_feature_layout.py). Preserve the original independent psql assertion for all 200 batches rather than expand the dependency graph or change the oracle. Do not reuse credential hashes across distinct fixture accounts: step-up proofs are bound to exact stored hashes. No workload, TTL, feature set, receipt, runner count, or security assertion reduction. First-run cache warming may temporarily increase time. Measure wall-clock critical path and aggregate runner-seconds before merging.

Reference: https://github.com/calex794/tor/actions/runs/46730708493
