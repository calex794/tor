# PERF-STATIC-18 — IndexNow bounded batch authority and settlement

F-08/S060; base f9c0d1296ac163230c2411723e0b1f8a753ab314. Preserve the SEO-UNIFIED and sender
resilience contracts. The existing dispatch cycle is at most 32 claims.
Previously there was one live eligibility query and one settlement query
per claim. Now use one eligibility statement per distinct trusted gate
shape (book, verified chapter, withdrawn chapter, topic), at most four,
and at most two settlement statements (deferred versus submitted).
An all-book 32-URL batch with all claims current changes these 64 client
SQLx statements into 2. Including acquire, claim, final sender check and
release: 68 -> 6. Mixed paths have at most 10 statements per full cycle.
These are static bounds, not measured latency or fewer underlying
eligibility checks. SQL evaluates each exact revision and lease.

Reuse the same gate() fragments and bind all data. Validate bounded,
unique inputs; map ordinal rows to original order; disabled scope,
invalid live eligibility or missing/stale rows are false. The final
sender check and global cooldown commit remain before the remote request
and before submitted-row settlement respectively. No connection held
across provider I/O. Deferred rows keep the 60-second retry. Accepted,
retry and stale reporting remain distinct; provider acceptance is not
proof of indexing. Batch UPDATE is atomic, a failed batch leaves matching
rows retryable; no global sender policy, HTTP transport, flag, migration
or public route change.

Extend the existing serialized isolated PostgreSQL fixture with a
32-claim batch (30 book, verified chapter, topic), scoped denial,
wrong sender epoch, duplicates, stale revision, expired lease, accepted
retry and mixed held-book/withdrawn-chapter dispatch. Existing resilience,
SEO HTTP and browser acceptance required. Mock provider only. No egress
or production deployment.
