# GLOBAL-04A — first browser JavaScript coverage tranche

Parent #1752 at 0b6c4b3edfdff7c1bab163a9e223281a7574d65f. Existing Chromium/Playwright acceptance,
no additional browser runner or production changes. Six existing
scenarios (visual smoke, appearance, reader, auth dialog, paid
reader mock, chapter-file import) explicitly start/stop JavaScript
coverage on their directly created pages. Real local demo and
disposable PostgreSQL browser jobs keep all existing assertions.
Coverage opt-in follows the same manual input or marked PR branch.
Manual and automatic job bodies retain exact equality except gate.

All 32 tracked JavaScript assets in crates/web/assets at review
time are inventoried dynamically. Only scripts from the explicit
loopback fixture origins with exact tracked source digest are
mapped. Do not retain source, URLs, DOM, requests or anonymous
script content. Missing source is distinct from observed exact
source and unobserved files. Stale or changed asset bytes fail.
JSON ranges are in UTF-16 source units, not lines. Nested V8
zero-count ranges override enclosing executed ranges; equal-span
ties conservatively require all active counts positive. Union
uses source identity and ranges, never summed percentages. Four
Node unit tests and three architecture tests cover semantics,
wiring and lifecycle. Reports published only on passing jobs.

This is not whole-browser or whole-project coverage. V8 ranges
can include whitespace and comments, and navigation may reset
coverage even with resetOnNavigation:false. Scripts started by
nested uninstrumented helpers, inline/dynamic scripts, workers,
other Chromium scenarios, CSS and server templates remain open.
The paid reader mock is not real PG/MinIO browser acceptance.
First actual report and then expanded scenario coverage required.
No new dependencies, fuzzers, live endpoints or deployments.

Reference: https://playwright.dev/docs/api/class-coverage

## CI follow-up: server bundles and JavaScript-disabled acceptance

The no-JavaScript catalog acceptance remains mandatory but is not instrumented.
Rust serves exact concatenations for free and paid reader scripts and the
S3 progress script. Reconstruct the three reviewed bundles, verify the entire
runtime source digest, and clip UTF-16 executed ranges to each tracked source
file. Generated separators/wrappers are not counted. Direct exact assets
served by isolated mocks remain valid. Changed content of known assets or
bundles still fails closed. Source-unavailable components remain unresolved.

## Public asset URL reconciliation

The coverage collector now recognizes the current public URL aliases while
retaining original tracked source identities. The free reader bundle starts
with the free progress source; the former standalone free reader source is
not part of that response. Existing paid and S3 progress bundle projections
use their current URLs. Exact byte equality and range validation remain
mandatory; unobserved assets are not counted as covered. The independent
archive bundle and release-specific transformed JavaScript are not added as
new coverage claims here. Tests exercise current URL aliases, missing sources,
exact bundle projections and mismatched source rejection.
