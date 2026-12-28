# DROP-U1n: inert encrypted PACK catalog

Candidate schema only; no active placement or reader change. Refs #1613.

The original storage_objects row, canonical SINGLE key, immutable version,
release, manifest, content hash and encryption envelope stay unchanged.
A separate pack header and ordered member rows describe physical ciphertext
ranges. All rows are immutable, the original SINGLE remains authoritative.

G's trusted offline caller records only an independently read-back
VerifiedEncryptedPack. Header and all members commit atomically. SQL checks
exact attached bodyless released identity, registered digest and length,
canonical AAD, private bucket, contiguous complete bounded ranges and
duplicate prevention. Identical replay succeeds; different receipt or
invalid member fails. A deferred constraint refuses incomplete or
overlapping candidates even via direct SQL. SQL does not prove remote bytes;
only G's readback does. Neither candidate existence nor tariff is entitlement.

Real disposable PG18/MinIO fixture exercises two published encrypted
chapters, exact range reads, unchanged SINGLE, retry, wrong edition,
incomplete/overlap direct SQL denial, immutable rows and tariff independence.

No data backfill, active generation, new startup path, removal of SINGLE,
tariff guard, Layer change, GC or deployment. Next: fenced active generation
and trusted range reconstruction, read/recheck around provider I/O, then
migration/recovery/paid and Layer parity before any live cutover.
