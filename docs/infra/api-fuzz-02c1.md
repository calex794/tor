# FUZZ-02C1 — isolated authorization and financial mutation tests

Accepted base d80b92be1068d4b8ab05d08e10326cc9c0685050. FUZZ-01/02A #1732 accepted after
25/25 Integration CI and Repository rules. FUZZ-02B #1736
identified one decoded lexical cursor regression and its fix is
under separate CI. This package is independent; do not combine
acceptance without testing the resulting exact tree.

Reuse the existing S020 commerce integration target and its
mandatory name filter s020_age_checkout_http_. New test executes
only on the exact disposable PostgreSQL tor_ci URL and requires
the existing explicit synthetic checkout enable flag. Create fresh
synthetic owner and buyer sessions, one basic paid book, three
paid chapter editions and a buyer wallet with 1000 minor units.
Use the actual authenticated Axum router in-process. No external
HTTP, payment gateway, real wallet, provider or production data.

Two fixed seeds; two checkout routes; eight mutation families;
eight cases per family per seed: 256 denied-request candidates.
Families: session cookies (absent, malformed, unknown, duplicate);
Origin; CSRF; idempotency key; chapter identifier; version identifier;
nonpositive prices; unexpected client authority fields. All requests
retain the expected JSON shape except the explicit extractor cases.
Assert exact denial status, no new cookie, no redirect, no leaked
receipt fields or private body, and no-store for handler denials.
After each family verify four real PostgreSQL invariants: buyer
balance, purchase facts, wallet entries and purchased rights.
A bounded seeded campaign may repeat edge values; do not interpret
256 requests as 256 distinct inputs or exhaustive coverage.

Eight explicit controls: successful private library read; one
single purchase and replay; one batch purchase and replay; revoked
library read and both revoked purchase attempts. Assert exact debit,
purchase/journal/right counts and replay without additional effects,
then verify live session revocation blocks further access. This is
a bounded authorization/checkout mutation campaign, not coverage-
guided, comprehensive stateful fuzzing or a security certification.
The post-mutation positive controls prevent a vacuous all-denied run.

Run only with the existing isolated migrated fixtures:

    TOR_PAID_CHECKOUT_ENABLED=1 cargo test -p tor-web --test s020_age_checkout_http_pg s020_age_checkout_http_fuzz_authorization_and_finance -- --ignored --nocapture

No production source, schema, dependencies, gate or deployment
changes. Local Rust compilation/rustfmt not checked. Actual
execution and status counts require exact-head Integration CI.
Next: expand controlled actor isolation, protected reading, S3
grant fixtures and state-machine/property testing.
