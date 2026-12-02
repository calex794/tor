# ENOT-UI-MOD-01 — primary moderator workspace

H-01/H-11/H-12. Candidate stacked on #1480 with the corrected exact CSS fixture.
- Registration, cover and deletion queues reuse shared report filters, empty states, record cards and responsive four-destination navigation. Keep actual counts, selected filters, cursors, decisions, preview routes and existing details. Control visibility and hold forms belong to the same book card, not detached from it.
- Reuse the common record and native form roles in the separate confirmation screen. Destructive actions still require the existing confirmation; no changes to POST parameters, CSRF, revision checks, role gates, self-moderation, history, S3 or business logic.
- Reuse real no-JS PostgreSQL browser fixture for authorized GETs, selected filters and empty search at 390/1440 light/dark, navigation/control geometry and post-revocation denial. Keep prior REC save/rollback; existing PG/HTTP decision tests remain. Populated review/confirmation screenshots and remaining history, signals, layer covers and issue queues need separate visual review.
- No deployment. CI and manual review pending.
