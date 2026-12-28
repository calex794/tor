# FLOW-STANDARD-02 — single read authority

The explicit compact mode reads `flow_engine_hourly` for administrator
reports, global card signals, organic home discovery and editorial home
pacing. Legacy remains the independent historical/rollback dataset.
Never union these tables: old shadow traffic overlaps.

Use the same closed UTC boundaries, bounded scopes, live book eligibility
and bound request values. Compact ranges retain bare `bucket_ms` so indexes
remain usable. Compact duplicate bits are exposed as the diagnostic replay
column, not as paid or unique impressions.

The administrator can select the independent archive with
`?dataset=legacy` or the compact source with `?dataset=compact`.
No shadow comparison panel in either explicit dataset. Archive windows in
compact mode do not claim live legacy completeness.

The common epoch fence currently protects compact admissions but its
historical completeness report belongs to the old collector. Until
source-aware compact health is implemented, compact report coverage is
unknown, automated low-exposure promotion and editorial pacing use the
existing safe fallback, and card signal episodes have a distinct scope.
This is intentional, not a completed release.

PostgreSQL acceptance seeds different counts in both sources and verifies
compact-only reporting, campaign filters, global signal deltas, explicit
archive reads, and fail-closed policy evidence. No production flags,
deletions or migrations are included.
