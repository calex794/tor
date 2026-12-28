# HOME-05B2C — lower homepage shelves

Latest added, real free releases and optional rising-reader shelves use the
same explicit book/genre/tag/fandom/owner exclusions as recommendation discovery.
The server hashes the existing session cookie. SQL resolves only a live session
of an active account; no caller-supplied user ID. Missing/revoked/expired sessions
retain guest visibility. The existing public basic-only policy, ordering,
release provenance, growth scoring and limits remain unchanged. Exclusions
apply before LIMIT. No analytics, writes, new migration, shared personal cache
or change to direct book access. Guest SQL remains independent of preferences.

Acceptance: PostgreSQL rising session regression, real HTTP homepage fandom
exclusion and guest/other-account/direct-book controls. Additional before-LIMIT
and release integration evidence required; no production deployment.
