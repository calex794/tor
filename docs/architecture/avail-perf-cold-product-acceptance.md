# AVAIL acceptance — distinguish core and new default product cost

PERF-02c's 18-query ceiling was measured before REC and editorial rendering
became default-on. Those surfaces introduced session resolution, selection,
and read-only transaction setup even with no approved contextual generation
or live editorial campaign. S059 browser/security journeys succeeded but
the original undifferentiated request-cost guard failed.

Preserve the historical core-only ceiling. Explicitly stop REC/editorial in
that isolated measurement process, then restart the same book/session fixture
with both settings absent and require a real REC panel. Keep 16 independently
sampled SQLx traces per mode. Print numerical samples before asserting so
failure evidence survives. Require a held/inactive model and empty eligible
book-detail editorial slot for the cold-path comparison.

An advisory read of model policy skips the optional generation transaction
when it cannot serve. Its outer deadline and live generation/ACL predicates
remain. An editorial existence probe skips session resolution and the full
selection transaction on empty slots; positive candidates still pass every
existing session, age, preference, campaign and host check. Neither hint is
cached or grants authority. Concurrent activation may appear next request.

Expected maximum incremental cold-path p50 is four SQL statements for
guests (one editorial probe, three REC reads) and nine for authenticated
readers (up to five additional session statements, counting transaction
boundaries). These are code-derived acceptance ceilings, not measured
results. Active models/campaigns retain the existing dedicated PG/Chromium
tests; their latency and capacity require separate production-shaped
measurement. No user-visible feature is disabled by this patch.

Integrate AVAIL-01 through AVAIL-03f with current main and preserve the
unrelated email-confirmation module. Correct the exact Rustfmt diagnostic
from #1433. Do not merge or deploy before exact-head integration acceptance.
