# HOME-05D3C2 — optional personalized discovery shelf

The new shelf is disabled unless TOR_HOME_DISCOVERY_ENABLED=1 at application
construction. It is not a rollout. A guest or invalid session does not get
discovery cards or start its refresh. A valid live actor reads one shared,
process-local FLOW snapshot of low exposure. Cold/contended/expired snapshots
yield no shelf; at most one bounded 950ms refresh per 60 seconds is reserved
per process, with a 120s monotonic TTL. Failed or unhealthy refreshes clear
the snapshot. Older reservations cannot overwrite newer ones. REC still
checks the database clock, exact observation window, session and exclusions
and scores only confirmed low-exposure basic books, at most 12 cards.

Both optional shelves now share a 200ms total I/O budget. Their independent
150ms selections run concurrently; cover lookup is batched/deduplicated and
limited to 30ms, and CDN projection uses the remaining budget. A failure
does not make the core homepage unavailable. Shared refreshes are detached
bounded reads, not part of the visitor's latency budget. No new per-reader
cache, analytics channel, migration, script or CSP permission is introduced.
The section explains the actual selection evidence, not quality or unvisited
history. Existing organic card observations remain the only observation path.

Order settings migrate valid five- and six-shelf lists by appending the new
IDs. Empty shelves have no visible controls; existing DOM nodes and proofs
are retained. Cross-shelf duplication and position quotas are deliberately
left for HOME-05E. Both flags remain off until full PG, flag-enabled browser
acceptance, and 100k/1m load measurements establish behavior and cost.
