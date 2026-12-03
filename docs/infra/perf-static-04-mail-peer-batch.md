# PERF-STATIC-04 / E-08 / H-08 / S057 — mailbox peer name batch

Source: PERF-STATIC-03 advisory scan in PR #1440. In the actual authorized
mailbox, group index and group invitation HTML handlers, each peer display name
was loaded using a separate `PgAccounts::user_display_name` query.

Reuse the existing `user_display_names` account repository projection
(`SELECT id,display_name FROM users WHERE id=ANY($1)`, max 200 IDs).
The actor-scoped mailbox is already capped at 100 rows; only eligible peers
are supplied to the helper. No extra query for an empty page. Preserve the
mailbox order, pagination, missing-peer omission, group-member exclusion,
former-member precedence, HTML escaping, private responses and fail-closed
database errors. No schema, account repository, permission or API changes.

Evidence plan: the existing isolated PG acceptance target `mail_http_pg e_08_`
includes the new fixture with 100 real mailbox peers. It compares SQLx
completion events of the historical scalar projection against the batch
projection (expected 100 to 1) and checks real HTTP routes, limits, order,
membership exclusion, empty pages and outsider denial. Counts are SQLx
completions, not server execution time or production latency. Test-local
subscriber does not record SQL text, parameters or personal data.

Run:

    cargo test -p tor-web --test mail_http_pg mail_peer_batch::e_08_mail_peer_batch_preserves_html_and_bounds_query_completions -- --ignored --exact --test-threads=1 --show-output

Use the repository's isolated PostgreSQL fixture only. The numbers are
acceptance expectations until verified by successful CI; no speedup is
claimed for the whole page.
