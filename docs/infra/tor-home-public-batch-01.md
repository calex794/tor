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
