# DROP-U1u: archived Layer FREE browser images

Refs #1613. Requires both explicit encrypted archive source and image extension
plus the browser negotiation header X-Tor-Layer-Assets: same-origin-v1.
Only the verified encrypted text response confirms the image mode. Existing
body-only readers, legacy SINGLE/PACK transports and default startup unchanged.

Verify body digest and size before parsing canonical standalone private image
markers. Other Markdown and HTML remain inert. Same-origin POST with existing
session/CSRF, version expectation and object UUID; no S3 URL or decryption key.
Limit 64 distinct images, each at most 8 MiB, sequential bounded retrieval.
Repeated references share one verified response. Decode raster Blob in memory,
revoke temporary URL; failed image read/decoding prevents DOM publication.

Mandatory PG18/MinIO/Chromium evidence DROP_U_LAYER_ARCHIVE_ASSET_CHROMIUM_OK:
real archived illustrated edition, desktop/mobile, two references to one image,
external Markdown inert, no provider request, original reader compatibility.
Independent historical subscriber revocation after verified MinIO image I/O:
DROP_U_LAYER_ARCHIVE_ASSET_INFLIGHT_REVOKE_OK. Active/paid Layer image migration
remains separate. No production activation, tariff change, migration or GC.
