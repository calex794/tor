# ENOT-UI-ADMIN-02 — remaining primary admin sections and report family

Stacked on ENOT-UI-ADMIN-01 (#1476), following rustfmt correction.

- Authorized audience overview, books, genres/tags, canonical reading, visits, funnel, returns, detailed book/group returns, hourly reading, SEO, public pages, signals and exposure use one shared audience layout.
- Support index and admin chat, editorial campaigns, surprises, refund search/detail, and sitewide continuation statistics reuse the admin shell. Public support, author continuation statistics, error responses and existing security gates are not wrapped indiscriminately.
- Continuation report table has a local scroll region rather than whole-page overflow. Refund search uses shared controls.
- Existing PostgreSQL browser journeys add active-section, overflow, role-loss, and public support separation assertions. Admin support screenshots and surprise desktop/mobile screenshots join existing artifacts; recommendation admin no-JS test includes the authorized refund search and denial after role revocation. No new mutation scenarios.
- All existing primary menu destinations now use common navigation on their principal pages. Specialized admin recommendation subpages, mail activation/error flows, paid reader admin tools, and moderation need a separate inventory. Forms, filters, tables, statuses and visual QA remain separate work.
- No changes to endpoints, request parameters, privileges, SQL, CSRF, audit, financial behavior, data retention, or deployment.

Status: pending CI and review of actual screenshots.
