# RUST-NUMERIC-02A / S062 / G-09 — checked PACK/storage boundaries

Base main: 8f07eac5a183967645e4f59e5979b89cea8a864c.
Production baseline run 48298878880 / artifact 16282826115:
75 storage numeric coordinates (41 source including inline tests,
34 integration tests/examples). Six files below account for 14,
including two retained fixed test-fixture casts.

| Path under crates/storage/src | Production coordinates |
| --- | ---: |
| repositories/encrypted_pack_catalog.rs | 3 |
| repositories/encrypted_pack_catalog/selection.rs | 1 |
| services/encrypted_pack.rs | 3 |
| services/free_pack_compaction.rs | 2 |
| repositories/free_inventory_list_s3.rs | 2 |
| repositories/free_pack_range_s3.rs | 1 |
| Total | 12 |

Previously approved PACK size is bounded to 16 MiB and inventory
listing to 128 objects. These bounds already protect the conversions
on supported platforms; they are not demonstrated vulnerabilities.

Check conversions into PostgreSQL bigint, S3 signed length and platform
usize. Check addition/subtraction at frame boundaries and compaction
budget sums. Use fallible slice lookup instead of direct indexing when
verifying downloaded encrypted bytes. Invalid input returns existing
Invalid/Corrupt errors; exact provider metadata comparisons fail closed.
No changes to SQL, schema, transaction order, object identifiers,
ciphertext, crypto, S3 paths, digest verification, selection generation,
entitlement, fallback policy, limits or request count.

Tests: retain independent decryption and mutated/truncated PACK cases;
add exact maximum catalog frame, one-byte overrun and u64::MAX offset.
Extend provider metadata rejection to absent, negative and maximum
signed length. Existing PG/S3 integration tests remain required.

Retain two fixed fixture indices in free_pack_compaction.rs
(three-element array). No new dependencies or lint suppression.
The overlapping encrypted_pack_s3.rs is deferred until #1659 cleanup
is integrated. Remaining 61 coordinates require separate review.
No merge/deploy. Acceptance: fmt, unit, required Integration CI,
Repository rules, subsequent combined advisory audit.
