# DROP-U1w: paid and live Layer verified raster browser

Refs #1613. Requires separate opt-in chapter and asset extensions plus explicit
X-Tor-Paid-Assets: same-origin-v1 negotiation on the text response. Existing
text-only and JSON clients retain their prior behavior. After negotiation
the image loader never falls back to a bearer grant. D determines the edition;
the browser echoes the verified chapter version and exact canonical image UUID.

Same-origin authenticated POST, verified chapter/version/object identifiers,
bounded byte count, SHA-256, raster signature, dimensions and browser decoding.
No S3 capability or DEK reaches the browser. Preserve direct reading progress;
Layer creates no direct purchase controls or facts. Existing lazy queue
keeps at most two image requests in flight per page and twelve live Blob URLs.
Layer blob CSP is enabled only with both extensions. BFCache restoration
reloads the authorized page; external Markdown and HTML remain inert.

Separate bounded 64 raster requests per actor per minute, matching the
publication cap; old text and JSON grants retain twelve. The four shared
server concurrent permits and 8 MiB / ten-second raster bound remain.
The quota is an initial policy, not a measured throughput guarantee.

Real PG18/MinIO/Chromium witness DROP_U_PAID_ASSET_VERIFIED_CHROMIUM_OK:
direct purchase and active Layer, desktop/mobile, image decoded to 1x1 raster,
zero provider requests, exact POST provenance, and corruption failure without
fallback. HTTP fixture also proves thirteen successful raster reads without
exhausting the legacy quota. Missing proof fails the paid acceptance lane.
No normal startup activation, migration, tariff switch or deployment.
