# DROP-U1t: archived Layer FREE image source

Refs #1613. Explicit opt-in assembly only, behind the existing archived Layer
router and a separate verified asset source extension. No normal startup call.

POST /api/v1/reader/layer/free/{id}/assets/{version}/{asset} requires a live
session, exact same Origin and double-submit CSRF. The version is an expectation,
never a source of rights: D resolves the frozen edition independently. C
requires the exact encrypted registry, release, manifest and deletion snapshot.
B checks immutable image membership and G verifies/decrypts the registered raster.
C repeats B and D/C identity and the original live session before returning bytes.
No S3 capability, key, public/saved fallback, redirect, Range or reusable cache.
Limit: four concurrent requests, ten-second budget and at most 8 MiB of image
plaintext. Existing body-only archival reader continues to reject illustrated
encrypted editions until its renderer is accepted.

Free-lane PG18/MinIO proof: real Layer purchase, exact image of a genuinely
published encrypted edition captured during ordinary deletion, extension-off,
outsider, wrong version/object, missing Origin and real term revocation.
Mandatory evidence: DROP_U_LAYER_ARCHIVE_ASSET_HTTP_OK. Browser marker parsing,
in-flight asset revocation proof, paid/active Layer asset migration and production
activation remain separate. No migration, new crypto format, tariff switch or GC.
