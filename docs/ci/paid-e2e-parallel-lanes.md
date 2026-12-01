# I-07 / I-12: parallel paid E2E acceptance

Baseline main run 46714788004, job 142888920470: approximately 20m15s wall time, including 357.31s for the actual 100,000-chapter worker test, 164.96s for the purchased grant PG/MinIO/browser fixture, real 30s/90s URL expiry, and repeated Cargo feature builds.

The existing logical paid_e2e selection becomes a three-child fail-fast:false matrix in both the integration and manual workflow:

- paid: existing purchase, historical paid/Layer rights, WebCrypto and actual URL expiry, operator authorization, author edit and scheduled publication; keep short-lived grants next to their browser consumers.
- free: existing FREE snapshot, author and private historical Layer checks, inventory PostgreSQL and S3 checks.
- import: independent operator reconciliation fixture followed by the unchanged worker script (fresh tor_test DB, exact FREE feature set, fault tests and 100000 chapters); retain all six original foundation markers.

Every child has its own disposable PG18 and checksum-verified MinIO, unchanged service privileges and test arguments. Every successful child records an exact checkout SHA/lane receipt. Only import writes the original combined foundation receipt. The required gate demands all three distinct receipts, including the original six markers, and the release auditor requires all three Jobs API child names. No child is optional; missing/failed/skipped/old-SHA receipts fail closed. No deploy changes.

Keep per-lane cache keys and unique artifact names; the original paid screenshot artifact name remains unchanged. First-run cache warming, runner availability and extra total runner-minutes may limit wall-time gains. Target 8–11 minutes with concurrent warmed lanes; measure actual timings before claiming improvement. No business, DB schema, test TTL, test count, or production feature changes.

Baseline: https://github.com/calex794/tor/actions/runs/46714788004
