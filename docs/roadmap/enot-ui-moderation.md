# ENOT-UI-MOD-01 — primary moderator workspace

H-01/H-11/H-12. Candidate stacked on #1480 with the corrected exact CSS fixture.
- Registration, cover and deletion queues reuse shared report filters, empty states, record cards and responsive four-destination navigation. Keep actual counts, selected filters, cursors, decisions, preview routes and existing details. Control visibility and hold forms belong to the same book card, not detached from it.
- 2026-12-25 product update: routine registration and cover decisions submit directly from the authorized queue. Refusal expands a native details control with a mandatory reason. Deletion, current-cover withdrawal and book blocking retain explicit in-place confirmation. The previous confirmation page is removed; an old unfinished POST without confirmed=yes fails closed with HTTP 400. No new authorization, database, audit or S3 semantics.
- Reuse real no-JS PostgreSQL browser fixture for authorized GETs, selected filters and empty search at 390/1440 light/dark, navigation/control geometry and post-revocation denial. Keep prior REC save/rollback; existing PG/HTTP decision tests remain. Populated review/confirmation screenshots and remaining history, signals, layer covers and issue queues need separate visual review.
- No deployment. CI and manual review pending.
