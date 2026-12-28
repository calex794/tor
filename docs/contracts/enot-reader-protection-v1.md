# ENOT reader protection — first implementation slice

Source: NEwBOO donor at `17125ef758a791e9630505c14d24f7fe65aed228`, `reader_font_session_service.py`, `reader_protection_service.py`, `reader_protection_preflight_service.py`, `reader_protected_fonts/manifest.json`. Donor defaults protect purchased/member reading rather than FREE/owner/admin. TOR must retain the existing guest policy, historical entitlement, age and admin-hold checks as authority. The author controls whether to request protection, not SEO.

## Core
- Shared restricted Markdown tokenizer renders private-use Unicode glyphs in the existing safe HTML structure and preserves UTF-16 offsets. Protected links render their encoded label only, not a plaintext destination.
- Repertoire v1: 504 characters; 30 deterministic compatible profiles with immutable lazy mapping caches. Existing SHA-256 dependency version, no new library family; no dynamic fonts or font generation per request.
- Unsupported visible characters and invalid encoders return errors rather than plaintext. Existing plain HTML and guest visible-text projection are unchanged. Pinned donor asset length, WOFF2 magic and digest validation. Test independently generated whole-map hashes and all profile bijections. No font assets have been installed in TOR.
- This is reversible obfuscation, not encryption or DRM. The donor mapping is deterministic and published, and screenshot/OCR extraction remains possible. Selection, screen reader, annotations and link behavior require explicit product acceptance. Unsupported CJK, emoji and unusual combining characters need a wider repertoire or an explicit preflight decision; do not corrupt the chapter.

## Admission before enabling a book switch
1. Port or regenerate the licensed server-private font artifacts, verify full manifest and visual glyph coverage before startup admission. Do not mount font files under public static assets.
2. Add owner-only book preference and audited CAS, default off. Prepare-only until every required serving path supports the protected mode. Preserve ordinary editing and purchased edition identity. Do not make a new SEO permission.
3. Keep fully guest-open eligible text ordinary for SEO. On protected authenticated reading, use a verified private same-origin delivery path with bounded profile capability tied to session, chapter and edition. Public FREE single/PACK source and range grants, direct PAID grants and Layer archive/current paths must not retain an alternative plaintext route for any chapter declared protected. Never revoke a purchase just because display protection is enabled; reject activation if compatible transport cannot be served.
4. Bind any watermark to an opaque, auditable session, not a public email or username. No secret keys or font maps in browser JSON. Private no-store responses; recheck current rights and revision after asynchronous storage work. A cache or previous signed URL cannot be used to claim protection is effective.
5. Preflight real chapter and metadata glyph coverage. Verify public and protected HTML, all raw-source paths, unauthorized/revoked/expired sessions, edition/Layer rights, accessibility, mobile/desktop/browser and performance. Maintain the existing SEO-eligible guest text and canonical/noindex policy.

## Private asset admission and offline acceptance

The same slice now provides `FontCatalog::load` in the Reading repository layer: an absolute private directory, all 30 fixed filenames, regular files only, exact lengths and SHA-256, bounded reads, immutable in-memory bytes. There is no request-time filesystem access, arbitrary filename lookup, partially loaded catalog, or unverified fallback. The paired `VerifiedFont` handle can render with the matching mapping; it is not an entitlement or session capability.

Provisioning is a separate operator action: obtain the exact 30 WOFF2 assets from the pinned NEwBOO checkout and the original Noto Serif 2.015 SIL OFL 1.1 copyright/license notice. Install outside public asset/static roots in a service-readable, non-writable directory. The private donor binary data is not present in TOR; do not generate or substitute arbitrary WOFF2 files with similar names. Do not copy donor credentials to CI.

Run actual admission and glyph acceptance (existing Cargo and Playwright toolchain):

```sh
cargo run --locked -p tor-reading --example protected_font_fixture -- /absolute/private/font/directory
node tools/protected_fonts_browser.cjs /absolute/private/font/directory
```

The example verifies all assets and emits only synthetic encoded HTML/size/digest fixtures. Browser acceptance loads the verified bytes privately, checks actual nonblank/distinct glyphs, identical sampled rendering across 30 different encodings, and desktop/mobile layout. It fails if the real bundle is absent or invalid; it does not substitute fake fonts or count as a successful visual run merely because the source exists. Normal CI includes negative loader tests without private assets.

This remains an unmounted foundation. No startup wiring, HTTP route, database migration, author switch, session font delivery, watermark or production activation is included. No claim of complete protection.
