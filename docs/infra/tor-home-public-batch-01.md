# HOME-PUBLIC-BATCH-01 — live homepage public shelves

The observed A4 HTTP result is still far below the 100 complete
homepage responses/s target. This bounded package removes one independent
pool checkout/SQL round trip per homepage request: newest public books
and recent real free releases now use one SQL statement with separately
capped, explicitly ordered CTEs. The standalone genre and release
projections and batch use identical SELECT definitions. The service
applies the same limit, uniqueness and ID-order validations. No caching,
new schema, elevated grants, parallel fan-out, pool size, advertising
algorithm, promotion budget or other runtime timeouts changed.
Both shelves now reflect a single statement snapshot rather than two
independent reads. Rising (opt-in), covers, editorial and recommendation
middleware remain separate. This does not claim that public SQL was the
dominant bottleneck; measure that independently with HOME-LOAD-03.

Test via the existing isolated PostgreSQL runtime acceptance: real
publications, exact ordered parity at caps 1/24, duplicate chapter
releases, invalid limits, immediate moderation hold/restore, closed pool.
Use serial test execution after the existing search_pg tests. No
deployment. Functional CI and subsequent comparable HTTP evidence are
required before production merge.

## Fixture correction

First CI exact head 517e4d8e: 23/25 jobs passed. The new test compared
both read paths successfully, but failed the positive release-membership
assertion because directly inserting chapter_publications is not a
first-release event. Move that test to tor-web (already depends on both
domains), use PgAuthoring::create_published_free_chapter and require one
real immutable release fact per chapter. Retain all original assertions.
No new dependency or change to product query. Keep the existing
architecture guard strict: foundation 61 timed invocations, total 176,
and assert the new serial test runs exactly once between search_pg and
f04_rising_pg. Prior expected totals were 60 and 175. Rerun full CI.
