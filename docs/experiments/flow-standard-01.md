# FLOW-STANDARD-01 — one authoritative target

Decision: COMPACT is the sole target architecture for new card analytics.
SHADOW is not a release requirement; legacy JSON is a temporary rollback
mechanism, not the oracle. Preserve existing historical data and schemas.

## Explicit staged configuration

- `TOR_FLOW_MODE=compact`: request-local trusted roster, one signed page
  witness, binary events and heartbeat. No legacy issuance/JSON callbacks
  or new shadow links. Invalid/missing compact keys disable observations
  rather than silently activating the old collector.
- `TOR_FLOW_MODE=legacy`: old path for rollback. Explicit choice overrides
  the old shadow flag.
- `TOR_FLOW_MODE=shadow`: compatibility for existing tests, not the target.
- Unset mode preserves deployment compatibility until the release is approved.

The shared durable epoch lease is retained in this step. Historical reporting,
recommendation/pacing reads, global signal consumers and any shared health
semantics must be migrated and accepted before switching production. Do not
drop historical tables or enable the production flag in this package.

## Acceptance

The isolated million-book fixture uses COMPACT only: 99 API requests/s,
one Chromium navigation/s, two progress lanes; short 180 seconds or
explicit 1800 seconds, followed by separate recovery checks. Browser DOM
rosters and acknowledged binary event masks form an independent oracle
against PostgreSQL aggregates, with zero new legacy proofs, legacy hourly
rows or shadow links in the fresh fixture. Duplicate deliveries are checked
by immutable receipts, not by comparing counts to legacy. The full profile
also witnesses real journal expiry. Resource measurements describe COMPACT,
not the former dual-write system. Missing/failed signals are not silently
counted as successful measurements. No deployment or production traffic.
