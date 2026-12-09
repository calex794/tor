# DROP-U1m: encrypted PACK physical proof

Status: isolated candidate, not an activated storage format. Refs #1613.

Existing chapter envelopes remain byte-identical (GZIP + AES-256-GCM,
existing AAD, DEK wrapping, object ID and hashes). A PACK proposal only
concatenates those ciphertexts, with an ordered in-memory member index.
No second compression layer, shared key or re-encryption. This is a
physical-placement experiment; no persistent schema has been selected.

- Retain the current 16 MiB PACK and 4096-member bounds.
- Validate the complete B-approved inventory before assembling; reject
  duplicates, non-chapter objects, size or digest mismatches.
- New private namespace is isolated from legacy Zstd PACKs. No signing.
  Offline immutable PUT, independent complete GET, whole and member SHA.
- Exact server-only Range response: Content-Range, byte count, encoding
  and selected ciphertext hash. Existing registered opener still checks
  the exact chapter/version AAD, KEK, GCM tag and bounded plaintext.
- Unit proof uses real encrypted chapter envelopes and rejects substitution
  and corruption. Real loopback MinIO test uses the existing provider lane.

## Before active placement

Persist a reviewed receipt and placement generation bound to B's exact
authorized inventory, including full readback proof and original registered
identity. Reconstruct only from trusted active PG placement. G selects
SINGLE or PACK, never from a browser locator; C/D recheck live authority
and placement generation after verified decryption. Paid and saved/Layer
entitlements must still resolve their exact version. No whole PACK grant.

Keep the old SINGLE bytes and existing Zstd placement and rollback logic
until real PG/MinIO/Chromium, recovery, tariff switching and GC/retention
parity pass. No production worker, route, schema, GC or tariff switch is
enabled by this package.
