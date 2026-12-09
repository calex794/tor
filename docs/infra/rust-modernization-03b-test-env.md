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

## Follow-up — historical FREE SINGLE/PACK and mixed Layer purchases

Eight additional mutation sites removed. The standalone SINGLE and mixed PAID
scenarios opt in via the environment of their exact child before any runtime
or database work; the optional paid-reader flag is set only when s3-paid is
compiled. Each continues using the existing production router constructors.
The preceding public PACK scenario retains its original environment. Only
its archive stage runs in a child, with the original immutable placement
receipt, owner/book IDs and two bounded synthetic bodies passed as a fixture.
The child reconnects using the same loopback PG/MinIO configuration and
executes the original archive, Range-revocation, Chromium and retention
assertions against the same objects. The parent awaits it before proceeding.
No database/production source/permission/configuration API change. Existing
fixture file and log outputs still use inherited RUNNER_TEMP and are emitted
by the exact child. The three historical reader scenario names are retained.
The earlier SINGLE/PAID fixture environment is now constant for the entire
exact scenario instead of toggled around router construction.

## Follow-up — recommendation preferences and age editor

Twelve further lexical mutation sites removed (four REC13 feedback, three
preference fixture, two browser age-editor, three HTTP age-editor). Every
recommendation test now starts with its actual original flag combination;
fixtures assert configuration instead of mutating the environment. The
recommendation default-on cases keep the primary flag absent, and the off
cases set it to 0. Existing contextual-admin and old-client assertions remain.
The S020 browser test runs with the flag absent; its HTTP companion runs the
explicit-stop phase in an exact child on the same disposable database, same
Book and owner/CSRF session, then continues with the original default-on
checks and verifies that the stopped phase left the Book tier unchanged.
Only synthetic fixture credentials are passed to that child, not emitted in
logs. No production config API, routes, or DB schema changes.

## Follow-up — reset/registration mail, Surprise, editorial and Layer

Sixteen further lexical mutation sites removed. The email resend and both
mail handoff fixtures keep their original flag sets in exact children. The
invalid quota key phase still exercises the real router and disabled handoff
before the configured queue is used. Surprise checks the disabled gate using
the same registered session. Editorial off phases use the same approved
campaigns. Layer's read-only and page-stop phases use the same real offer,
version and buyer wallet before normal checkout, with the original 450-minor
balance checked again in the parent. Financial opt-in is still required by
the original test runner; no production flag bypass is introduced. Test-only
credentials stay inside child process inputs. Repaired S020 guard to assert
the new exact child wiring and prohibit global environment mutation.

## Follow-up — auth spray mode transitions

Seven further lexical mutation sites removed. The original enforce router
checks CSRF and the source fence; exact off/observe children share the same
registered actor, alias, cookie and PostgreSQL account/source counters and
run in order. The parent then rechecks enforcement against the original
persistent counters. Both child exit status and execution marker are
required. No changes to the authentication guard, password handling, retry
budget, production config or SQL. Editorial's final revoked-role checks
also execute in the original explicit-stop configuration. All 52 production
baseline deprecated_safe_2024 diagnostic locations were assigned to these
fixture packages; actual new diagnostic count must be established by rerun,
not by subtracting lexical sites from compiler diagnostics.

## CI repair — nested harness and historical purchase

The first compiling CI exposed a stale reference to the old read-only Layer
router in the post-purchase check (E0425). Run those same historical term
assertions in an exact child with checkout stopped, after the real purchase.
The PACK scenario is also mounted as a module of free_author_s3_pg. Qualify
child names with the helper's actual module path (without the crate name),
for both libtest exact filtering and execution markers. The zero-test guard
remains mandatory. Private probe entry points never start another child in a
broad ignored-test run. Added a module-path qualification control. The
changes are based on observed CI failures, not a confirmed green rerun.
