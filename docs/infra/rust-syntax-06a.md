# RUST-SYNTAX-06A — const functions, small crates

## Scope and policy

Production audit run 48445263834, artifact 16354406272, snapshot
a00f816081cb45e0282453cc6331ab369ba54150 (tree identical to
accepted main 7abf2f70fd5eccce4471480f8b882b97f4c0d014).
Read cargo.jsonl and deduplicate primary file/line/column coordinates.
529 missing_const_for_fn diagnostics across 20 crates. Begin with
the seven smallest crate groups, 20 coordinates. Verify original
source at each coordinate; make const an intentional contract for
stable pure mappings, not an automatic response to the lint.
Public const capability is an API commitment. Runtime service
construction, mutable configuration and policy checks need not
be const solely because the current compiler permits it.

## Selected conversions (6)

Original paths relative to crates/ and original line:column.

| Path | Coordinate | Reason |
| --- | --- | --- |
| ads/src/domain/editorial.rs | 40:5 | Stable action wire labels |
| referrals/src/domain/mod.rs | 45:5 | Stable program wire labels |
| observability/src/services/trace/background.rs | 22:5 | Stable outcome labels |
| observability/src/services/wire.rs | 26:1 | Fixed route discriminant map |
| observability/src/services/wire.rs | 37:1 | Fixed status discriminant map |
| ingest/src/services/image_pipeline/validate.rs | 12:5 | Fixed supported MIME labels |

The production change is only the const qualifier on these six
signatures. Add five unit tests that call the functions in actual
const initializers; assert every mapped label and wire value,
including invalid wire codes 5 and 255. No encoding, parsing,
authorization, input validation, error mapping, or ownership
behavior changes. Tests preserve the existing runtime witnesses.

## Intentional retention (14)

| Path | Coordinate | Reason |
| --- | --- | --- |
| imports/src/repositories/postgres.rs | 11:5 | Runtime PgPool constructor |
| route_intelligence/src/domain/mod.rs | 156:5 | Runtime observation/status and latency classification policy |
| referrals/src/repositories/postgres.rs | 69:5 | Runtime PgPool constructor |
| support/src/domain/mod.rs | 59:1 | Requester validation policy may evolve |
| support/src/repositories/postgres.rs | 17:5 | Runtime PgPool constructor |
| support/src/services/mod.rs | 65:5 | Generic runtime repository service constructor |
| observability/src/services/auth.rs | 76:5 | Runtime login counter snapshot accessor |
| ingest/src/repositories/cover_jobs.rs | 24:5 | Runtime PgPool constructor |
| ingest/src/repositories/outbox.rs | 33:5 | Runtime PgPool constructor |
| ingest/src/repositories/outbox_retry.rs | 114:5 | Runtime PgPool constructor |
| ads/src/domain/promo_offer.rs | 79:5 | Promo target validation policy |
| ads/src/domain/promo_offer.rs | 86:5 | Promo target classification policy |
| ads/src/repositories/editorial/mod.rs | 13:5 | Runtime PgPool constructor |
| ads/tests/editorial_pg.rs | 147:1 | Fixture constructed from live receipt |

## Accounting

20/529 original const candidates classified; 6 proposed removals,
14 retained. Remaining 509. Original cumulative Syntax/API
383/892 classified (including pending corrected #1719 and #1721,
counting each alternative once); 116 proposed removals including
9 accepted, 107 pending; 267 intentionally retained. Standalone
expected Production syntax count 877, combined expected 776,
subject to new exact-tree compiler evidence. No source path overlaps
with the selected earlier syntax packages are intended; verify when
combining. No measured speedup claim. No new dependencies, SQL,
schemas, lint suppressions, deployment or changed runtime policy.
Local Rust toolchain unavailable; require full integration, rules,
and all three advisory profiles, including formatter acceptance.
