# READER-LIBRARY-V10 — accepted reader library reference

Reference: user-approved TOR_reader_library_v10.html. This is a staged production port, not a new design. The existing private route remains the authority for access, saved and paid immutable editions, chapter positions, notification receipts and CSRF.

## Slice 01: native workspace
- Group the four implemented views into Library / Tracking / Account, use the reference's 224px sidebar and separate main controls/results panels. Keep the four existing routes and their labels rather than claiming unsupported status filters.
- On narrow screens retain UI-13's four visible native GET tabs; no hidden scroll or script dependency. Keep the existing standard/compact/cards preference, real saved/paid links and actor-scoped rendering. No new SQL or migrations.
- The mock's counters, search/sort, age controls, reading status/favorites, history and per-book new chapter progress must be backed by real bounded projections before they appear. Do not copy fabricated demo values.
- Next: reconcile reading status, favorites/follows and bounded history with existing repository contracts, then add combined filters/cursors and card metadata. Existing purchase history, deleted editions and resume links cannot regress.
- Verify 1440/390/320 real browser geometry, SSR no-JS/CSP, layout cookie, saved/paid access, cover redaction and all Integration CI jobs. No merge or deploy without approval.

## Slice 02: manual reading states, favorites and saved-shelf search
- Keep the existing bookmark and cursor contract. Add nullable private `reading_state` (reading/planned/read/paused/dropped) and boolean `favorite` to the same reader-owned row. Existing bookmarks remain unassigned and non-favorite; no history is fabricated. A manual "read" label is not a chapter completion, progress event, public like, follow or paid grant. The existing "Читаю" continuation tab still uses actual resume positions.
- Native saved-tab controls search literal title, filter manual state and favorites across the entire eligible shelf before the keyset. Page size remains bounded to 100; show actual page count, never invent a global total. Filtered requests use a transaction-local 1.5s statement timeout; no query per book. Layout and next-page links preserve filters.
- Preference POST updates only an existing actor-owned bookmark, requires same-origin/CSRF and live session/age/moderation checks in SQL. Removing a bookmark deletes its preferences with the row; unchanged existing pin, follow and purchase semantics. No changes to financial or content-access policies.
- Migration: additive columns, nullable state and constant false default, no data rewrite/backfill, index or destructive DDL. Existing code remains compatible after migration. Constraint validation can scan the bookmark table under DDL lock; measure on a representative backup before actual release and honor existing migrator lock/statement limits. Production migration and external restore have not been performed.
- Next: unified all-books/history projection including unbookmarked reading, real chapter counters, age controls and sorting; preserve explicit labels versus factual completion. Do not claim full V10 completed.

## Slice 03: saved shelf age, ordering and published-chapter progress
- Recent additions and title order operate across the eligible shelf before bounded keyset pagination. The title anchor is resolved from the same actor's eligible shelf; changed or removed anchors are not a grant. Filter and layout links carry the selected age/order.
- Age options are restricted by the existing live catalogue session/grant projection. The independent reading SQL still checks visibility, age, session and moderation for every result. Unauthorized exact age requests fail closed.
- Progress is a bounded, optional single SQL projection for the current page, counting only current published/released chapters and actor-owned completion facts. No synthetic percentages, no archived progress, no changes to manual state or purchases. Timeout omits the progress display; no new migration.
- Other reference sorts (recent reading/updates, rating, progress), unified all-books/history and final visual acceptance remain open. No production operation.

## Slice 04: completion history and additional stable sort choices
- Existing library GET route gains the history panel: first confirmed chapter completion facts, including unbookmarked books and currently visible paid/free chapters. It is not a log of every visit or reread. Live session and age/moderation checks precede pagination. Each page is bounded to 30 entries with a completion-date/chapter-id keyset and a transaction-local 750ms query deadline. No purchase IDs, text or new reading grants are projected. A timeout is displayed as unavailable rather than an empty history.
- Saved shelf gains oldest-first and latest saved-position ordering. Position order uses the existing actor/book cursor timestamp, with unsaved positions last; it is not an assertion of the last visit or a paid reading history. Sort choices preserve page cursors and native no-script navigation.
- No new migration. Global all-books union, rating/last-publication/progress sorts and performance evidence for very large completion histories remain open; browser comparison must verify five native tabs on mobile.

## Slice 05: unified direct-book shelf
- One deduplicated Book-ID keyset combines actor-owned bookmarks, visible saved positions, confirmed completions and readable direct chapter purchases. Live session, age and moderation gates apply. Archive rows require a saved bookmark or readable purchase; this is metadata/navigation only, never a new right.
- The All Books tab is bounded to 30 rows, uses existing library shell and private navigation, and distinguishes unavailable data from an empty shelf. Package-only entitlements remain in the existing package section until a direct reading fact exists; no synthetic counts or new migration.
- Other reference sorts (rating, last publication, percentage) remain deferred until a bounded indexed design is verified; exact browser acceptance remains open.
