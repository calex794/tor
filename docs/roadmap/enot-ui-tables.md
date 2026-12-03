# ENOT-UI-TABLE-01 — shared administrative tables and record cards

H-01/H-11/H-12. First bounded report slice after #1479 (b83a4593).
- Move existing administrative table rules to admin-reports.css; share native table roles with hourly audience tables. The focusable, named table region scrolls horizontally; the full page does not. Keep old selectors, bounded height, previous-period coloring and grouped headers. Numeric continuation and refund user IDs align at the end.
- Sitewide continuation table retains exact server cursor/order, data and owner scope. Refund user search uses three columns (name link, handle, ID), preserves the existing 12-result limit and audit; no mutation or new query. No pretend client-side sort.
- Keep password-confirmed session revocation and individual refund actions in record cards, not crowded tables. No changes to POST, password verification, CSRF, audit, financial gates, request identity or limits.
- Reuse Chromium/PG fixtures for observed/current hourly tables at 390/1440, sitewide continuation and known reader session GET. Verify local scroll, accessible region, table scope and actual data. Direct refund HTTP/PG test checks new search structure while retaining exact purchase, replay and denial checks. Existing route and privacy tests remain.
- No new JS runtime, routes, database changes, data exports or deployment. Actual CI and visual acceptance pending. More admin tables and moderation remain to be migrated.
