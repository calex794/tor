# GLOBAL-08D — current-main reconciliation and H-09 acceptance candidate

Historical instrumented integration run 49539236397 on #1824 checkout
da5763d5d486c7da60cbb89ecb1fa15ebf179f6a passed both H-09 tests.
Reading job 152526513522: 18 requests, 2 successful previews, 16 HTTP
429, zero HTTP 503; import P95 101 ms, readiness P95 57 ms, health
P95/P99 zero ms at log resolution. The reading profile was exported:
1,737 raw profiles, 126 test binaries, 1,007 mapped files. LLVM also
reported 36 functions with mismatched data; retain this limitation.
Do not combine this artifact with historical 980cfe2f coverage.

This is one successful stress run, not proven production throughput or
repeatability. The entire CI remained failed (22/25) due to two Clippy
lints in the new helper and its test. Candidate #1824 head 6664c23fb73b2276a9055dea249a03429afdb0e6
addresses these without changing status behavior, timeouts or the
acceptance assertions. Its exact-head CI remains required.

Reconcile #1756 with main c20e71e75e5e64d7ab010090cb83abf35657ce0f and stack the exact #1824
candidate so the next instrumented run tests one checkout with the
import fix. Keep #1824 and the predecessor PRs open until acceptance.
This deliberately includes production changes only from #1824; do
not deploy or merge into main as part of this measurement.

All 39 previous coverage paths are retained, except the shared reading
test is superseded by the #1824 version retaining its diagnostics and
assertions. Three additional #1824 paths and this note are included.
Four shared files have disjoint edits. The paid-reader browser script
combines V8 coverage start with the existing CDP Network/memory probe.
Preserve both instrumentation paths and existing assertions.
The manifest currently registers 14 fuzz targets; use the manifest,
not the old ten-target count. Measure all 13 test profiles, browser
ranges and SQL evidence on the new exact checkout. Historical 88.9484%
remains a partial baseline, not a current-main percentage.
