# RUST-NUMERIC-03 / A, E-08, G-02, S023, S062

Baseline: Production audit 48298878880 / artifact 16282826115.
Base main 8f07eac5a183967645e4f59e5979b89cea8a864c.
All 18 baseline Accounts (3), Mail (2), and Imports (13)
numeric diagnostic coordinates are classified below.

| Path | Prepared | Retained |
| --- | ---: | ---: |
| accounts/src/repositories/auth_spray.rs | 1 | 0 |
| accounts/src/repositories/scoped_actions.rs | 1 | 0 |
| accounts/src/services/recipient_dns_cache/mod.rs | 1 | 0 |
| mail/src/services/launch/tests.rs | 1 | 0 |
| mail/tests/quota_pg/registration_dispatch.rs | 0 | 1 |
| imports/src/repositories/s3.rs | 10 | 0 |
| imports/src/repositories/s3/tests.rs | 0 | 3 |
| Total | 14 | 4 |

Paths are relative to crates/. The Imports count includes three
i64-to-usize expressions with two diagnostic codes apiece.

## Accounts and Mail

Keep the positive-only auth spray retry delay and at-least-one
comment quota retry delay. Convert explicitly and retain the same
SQL, locking, retry windows and admission policy. DNS remaining TTL
uses checked conversion; an unrepresentable remaining time becomes
a cache miss rather than a wrapped TTL. Existing positive/negative
caps (86400/3600 seconds) remain unchanged. Added maximum u32
positive and negative DNS TTL controls to the existing unit test.

Use Instant::checked_sub for the stale mail test witness, with an
explicit fixture failure if the platform cannot represent it.
Retain the seven fixed registration-dispatch fixture indices
(0..=6) plus 82, which fit u8. No runtime mail code changed.

## Imports

Previously get_verified converted positive i64 metadata sizes to
usize with as before checking the limit. On 32-bit targets a large
positive size (e.g. 2^32+1) could truncate to a small size and pass
that comparison. This does not demonstrate a production exploit:
the current deployment architecture and other provider/digest checks
also matter. The new validation rejects negative, zero, oversized
or unrepresentable sizes before network I/O or allocation. Reuse
the checked usize for capacity and final length verification. Convert
PUT length to i64 once and reuse for HEAD and GET checks.

Keep the existing 700000-byte limit, stream cap, immutable conditional
PUT, hash verification, key policy and retry behavior. No public
API, schema, dependencies, storage format, or authorization changes.

Added non-network unit boundary controls for 0, negative values,
limit+1, an invalid caller limit, 2^32+1 and i64::MAX; exact minimum
and maximum sizes remain accepted. Retain the three signed length
casts in the existing fixed short-text loopback fixture.

## Acceptance

14 baseline diagnostic coordinates have prepared fixes; four
test positions are retained with a bound. No claim of measured
lint reduction before a repeated combined advisory audit.
Required Integration CI, Repository rules and relevant PG/S3 tests
must succeed. No deployment.
