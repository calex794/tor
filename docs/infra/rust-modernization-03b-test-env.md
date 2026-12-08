# RUST-MODERN-03B / I-02 — immutable test environment (S062)

Production audit #1638 reported 52 deprecated_safe_2024 locations, all in
integration tests. This slice addresses the five lexical environment-mutation
sites in audience sources, FLOW funnel, FLOW visits, outage and the shared
paid scenario (the latter is built by two test executables).

A multi-thread Tokio runtime is already active when the original flags were
set. A mutex or a single libtest thread cannot establish that no library thread
reads the process environment. Do not wrap those calls in unsafe blocks.

Keep the existing ignored scenario names, fixture flags, real PostgreSQL
assertions and failure behavior. Before opening the database, re-execute the
exact ignored test in a child with the original flags passed using Command::envs.
The child validates flags and emits an execution marker; the parent requires
both a successful exit and that marker. No global process environment mutation,
no configuration change in production code, no new dependency. Shared setup
asserts flags rather than mutating them. Test-only controls cover parent
environment preservation and a mismatched exact filter that otherwise exits 0.

Remaining dynamic feature toggles require a separate design: inject scoped
configuration into router construction or move the changing scenarios to
independent children without losing database state assertions. The 147
tail-expression destructor warnings require review of actual Drop side effects
before rewriting. Edition and compiler settings remain unchanged in this PR.

## Follow-up — dynamic CDN HTML configuration

The existing OBS-09 scenario toggled TOR_CDN_COVER_HTML_ENABLED and restored
it in Drop, even though AWS/SQLx may already have active threads. The HTML
path reads this flag per request as well as during router construction; a
constructor-only test override would not exercise the original contract.

Reuse the actual parent-seeded publication ledger, loopback MinIO and exact
verified immutable URL identities. Run the existing public page assertions in
two exact child scenarios: flag absent and flag 1. The shared helper accepts
explicit child environment overrides/removals and checks exit plus execution
marker. Keep parent environment untouched, preserve CSP/URL/private-key
checks and all existing publication/withdrawal steps. No production config
path or route changes. Four additional environment-mutation call sites are
removed; diagnostic reductions still require a fresh compiler audit.
