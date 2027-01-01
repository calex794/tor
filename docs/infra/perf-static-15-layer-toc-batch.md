# PERF-STATIC-15 — Layer TOC authority batching

D-05 / C-03 / S031,S032,S005,S065. Baseline 4327f4093ff94a991599c5583ebc03e89d31a264.
The existing page reads at most 61 candidates and returns at most 60. The
old second D check performed one SQLx query per returned protected row.
The page now performs at most one CURRENT paid batch and one archived FREE
batch, skipping empty groups and the lookahead row. For 60 paid rows the
changed authority stage has 60 -> 1 client SQLx statements; mixed archive
pages have at most 2. This is a static operation-count bound, not an observed
latency or VPS capacity gain. Anchor, cursor, revision, row query and
transaction operations remain.

Both single-edition delivery and TOC share the original eligibility SQL
with an array of chapter IDs. Archived FREE uses DISTINCT ON (chapter id)
with descending request revision, preserving the previous per-chapter
newest eligible snapshot. Missing/denied/mismatched rows fail closed. No
direct-purchase fallback, grant, new token, visibility or payment contract
change. The post-page authority queries retain a fresh statement snapshot;
a later read still independently revalidates the concrete version and signer
authority. Do not equate TOC metadata to a grant.

Validation: existing D-05 205-chapter PG pagination fixture now includes a
60-paid-row page with single-resolver parity, mixed pages, cursor revision,
hidden/future rows, age and term revocation. Archived-free PG test now
checks two frozen editions in one page, preserving old-term and V1 checks.
Existing Layer browser and archive acceptance must pass. No migration.
Benchmark/query-plan comparison on a populated isolated fixture remains
necessary before claiming a latency or CPU win.
