# FUZZ-14A — seeded queue and finalizer lifecycle

Reviewed on d8677bd836268591787ec6c4e472ba0a43ea89ad; consolidate the already successful four finance
sequences from #1768 (run 49101443901, exact FUZZ-11B_OK receipt) with
four new bounded import sequences. Existing chapter_import_job_finalize_pg
binary is already a mandatory serial ignored PG invocation. Each new
sequence queues two jobs, varies retry depth and body/count, checks
current lease, retries, expiry/reclaim, stale epochs, changed fingerprint,
owner privacy and immutable trace; then commits a draft, releases the
book and exercises one of four public-append outcomes. Verify every
transition against independent expected job state and exact original
chapter/version/body/publication/draft pointers and batch tombstones.
The two successful append paths preserve old chapter IDs and body; the
cancel and overlapping-number paths cannot add any chapter. Scoped
fixture clock changes only; no real S3 or HTTP required in this new
model test. Existing real worker, HTTP and S3 tests remain separate.

These are model-based PostgreSQL tests, not coverage-guided fuzzing.
Existing FUZZ-10C session/reset tests are included in the separate
global coverage consolidation #1756; do not duplicate them. Four
finance and four import sequences are not proof of all interleavings.
No new dependency, workflow, mutation catalogue, production source
or deployment. Exact combined CI and both receipts required.

## CI correction
The first compilation failed because tor-web intentionally has no direct
SQLx dependency. Move the state model into the existing books finalizer
integration test binary, which already uses SQLx. Add tor-imports as a
dev-only cross-domain test dependency; no runtime dependency or new
package version. Root lock adds the existing tor-imports edge only.
The original HTTP worker test remains byte-identical to main.
Synchronized against 29bd33902ce3b1bf810fc64b3dbffeff81e1ae43; fresh CI required.
