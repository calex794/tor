# READER-LIBRARY-V10 — accepted reader library reference

Reference: user-approved TOR_reader_library_v10.html. This is a staged production port, not a new design. The existing private route remains the authority for access, saved and paid immutable editions, chapter positions, notification receipts and CSRF.

## Slice 01: native workspace
- Group the four implemented views into Library / Tracking / Account, use the reference's 224px sidebar and separate main controls/results panels. Keep the four existing routes and their labels rather than claiming unsupported status filters.
- On narrow screens retain UI-13's four visible native GET tabs; no hidden scroll or script dependency. Keep the existing standard/compact/cards preference, real saved/paid links and actor-scoped rendering. No new SQL or migrations.
- The mock's counters, search/sort, age controls, reading status/favorites, history and per-book new chapter progress must be backed by real bounded projections before they appear. Do not copy fabricated demo values.
- Next: reconcile reading status, favorites/follows and bounded history with existing repository contracts, then add combined filters/cursors and card metadata. Existing purchase history, deleted editions and resume links cannot regress.
- Verify 1440/390/320 real browser geometry, SSR no-JS/CSP, layout cookie, saved/paid access, cover redaction and all Integration CI jobs. No merge or deploy without approval.
