# C-12 / H-05 / S065 — READER-ADMIN-01

Administrative access is a mode of the ordinary chapter reader. The canonical
/reader/{id} returns the common protected reader directly when the existing
ordinary read policy cannot deliver the chapter and live administrator access
is authorized. The old /read/odmen/{id} path remains a guarded compatibility
alias to the same renderer; no new navigation targets it.

Buyer and administrator protected shells share their markup, settings,
book link and TOC dialog. Actual titles, numbers and the nearby TOC window
come from authorized PostgreSQL metadata in display order; database IDs
remain routing keys only. One history selector displays chapter-local
version_no, combining the existing bounded, role-checked lists. Current sealed text uses the same loadLegacyPaidText request/decode
function as the ordinary paid reader, with administrator provenance.
The old plaintext/encrypted history APIs, private S3 and shared paid WebCrypto
decoder/renderer, current draft precedence, audit, Origin/CSRF, no-store,
noindex and no buyer progress/money effects are retained.

The ordinary public/free and already-authorized purchase paths keep their
existing behavior; this change does not convert an administrative inspection
into a purchase or expose private history to ordinary readers. The privileged
TOC is limited to 50 authorized neighbours on each side plus current;
the book link provides further navigation. No new browser-selected raw S3
access, metadata bypass or migrations.

Acceptance: real PostgreSQL in all three router modes, sealed and unsealed
canonical pages, actual titles/numbers, legacy protected alias, guest/moderator
and revoked-role denial, no private text/grant in SSR, common Chromium
settings/TOC on desktop/mobile and exact historical edition/PNG switching
with late-response rejection and zero purchase/progress writes.
