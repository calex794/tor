# RUST-NUMERIC-02B / G-09, S062: storage numeric boundaries

Baseline: Production audit 48298878880 / artifact 16282826115.
Base main 8f07eac5a183967645e4f59e5979b89cea8a864c.
The baseline contains 75 Storage numeric positions: 41 source paths
(including inline unit tests), 34 separate integration/test fixture paths.

## Second production slice

| Path under crates/storage/src | Original positions addressed |
| --- | ---: |
| repositories/free_chapter_s3.rs | 1 |
| repositories/free_expected_inventory_s3.rs | 1 |
| repositories/free_pack_proof_s3.rs | 1 |
| repositories/paid_delivery.rs | 1 |
| repositories/paid_delivery/verified_asset.rs | 1 |
| repositories/paid_delivery/verified_source.rs | 1 |
| repositories/registry.rs | 2 |
| repositories/registry/assets.rs | 1 |
| repositories/s3.rs | 2 |
| services/free_pack_proof.rs | 2 |
| services/free_pack_write.rs | 1 |
| Total | 14 |

Check provider signed lengths against unsigned expected sizes without
mapping failed conversions to an accepted absent value. Explicitly
check PostgreSQL bigint bindings. Apply the existing capacity cap before
the platform conversion. Check binary seek-table count and payload
conversions without changing the format or serialized bytes.

Existing limits protect the original conversions on supported platforms;
this is defensive hardening, not proof of exploitable bugs. No changes
to SQL, schema, keys, authorization, generation fences, digest checks,
network request counts, public API, dependencies or deployment.

Added tests for negative, absent, zero and excessive provider lengths,
and altered Zstd seek-table frame counts with matching recomputed
PACK/manifest digests. Existing real PG/S3 and deterministic round-trip
tests remain mandatory. No CI policy changes.

## Reviewed test-only positions

Retain four bounded fixture casts in free_pack_proof.rs (two fixed
short strings, two-frame seek table). Together with two inline fixture
casts retained in #1663, these account for six source-path diagnostics.

| Separate test path under crates/storage/tests | Positions retained |
| --- | ---: |
| drop_yandex_provider.rs | 3 |
| drop_yandex_unversioned.rs | 4 |
| fixtures/drop09_version_read.rs | 2 |
| free_chapter_storage_pg.rs | 11 |
| free_pack_range_s3.rs | 3 |
| free_pack_range_s3/encrypted_pack.rs | 2 |
| paid_author_source_pg.rs | 4 |
| perf_static_pack_cpu.rs | 2 |
| s3_private_provider.rs | 3 |
| Total | 34 |

These sites use small synthetic arrays, fixed text, synthetic generation
numbers, verified bounded PACK metadata or test fixture byte lengths.
No production input handling depends on these casts. Retention is scoped
to the existing fixture use, not a guarantee for arbitrary helper input.
Do not rewrite tests merely to reduce a warning count.

## Integration-deferred source positions

| Path under crates/storage/src/repositories | Count |
| --- | ---: |
| encrypted_pack_s3.rs | 2 |
| admin_s3_profiles.rs | 1 |
| free_quarantine_s3.rs | 1 |
| reconciliation_body.rs | 4 |
| reconciliation_reverse.rs | 1 |
| Total | 9 |

These overlap the Edition 2024/resource combined branch (#1659).
Reinspect the integrated versions and address numeric conversions there.

## Accounting and acceptance

Storage: 75/75 baseline positions reviewed/classified; 26 prepared
edits (12 in #1663, 14 here), 40 retained test positions, nine deferred.
These are baseline coordinates, not measured warning reductions.
Required Integration CI, Repository rules and combined advisory audit
must complete. No merge or deploy before acceptance.
