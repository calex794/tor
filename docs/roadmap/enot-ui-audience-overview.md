# ENOT-UI-AUDIENCE-01 — overview and report navigation

H-01/H-11/H-12, [Енот](https://app.notion.com/p/42732a84beec81b58d0cf6dfc26591cc). Stacked on #1478 at be896f82. Previous visual review found a long undifferentiated overview with duplicated report navigation and unstyled controls.

- Use existing page heading and shared native 44px GET controls. Keep days, time_zone, view, supported periods and selected values; the shared period form also serves the reading-time view.
- Four KPI cards use existing observed HTML and confirmed chapter reading evidence, not new queries. HTML saved totals reuse the existing quality/zero inference; absent or incomplete evidence is not turned into invented zero. Confirmed starts/completions/account counts are copied from the exact current reading period only when available. Distinct UTC windows and semantics are visible.
- Group all 14 distinct existing destinations into current aggregates, historical observations and promotion management; preserve existing test IDs and query contracts. Technical queue diagnostics and methodology remain visible and separate from the summary. Existing detailed reports, warnings and privacy boundaries remain.
- Reuse the real Chromium/PostgreSQL audience fixture at 390/1440: check four KPI cards against detailed evidence, filter geometry, report links, selected periods and retained ACL/privacy, real progress/replay and negative cases. Add unit assertions for known and unavailable values; preserve existing tests and screenshot captures.
- Shared admin-reports.css contains bounded report presentation roles for later reuse. No new routes, SQL, JS, financial behavior, data retention, measurement semantics, permission changes or deployment.
- Candidate: CI and manual review of actual screenshots remain required. Specialized report tables and moderator UI are not accepted by this change.
