# ENOT-UI-ADMIN-01 — shared administrative shell

Stacked on ENOT-UI-FORM-01 (#1475). First bounded admin migration; not all admin pages accepted.

- Existing authorized /odmen landing becomes grouped navigation; same known route set, optional S3 link only when s3-free is compiled.
- Common SSR shell wraps sessions, S3, audited internal mail, system mail budget/profile and organic recommendation-share settings. No new routes; every existing handler authorizes independently before rendering. No global interception, JavaScript dependency, role changes, CSP/CSRF changes, secret echo or mutation behavior changes.
- Desktop sidebar and mobile horizontally scrollable navigation. One current section indicator, 44px links, visible focus, shared typography, spacing and surface tokens. Sessions, S3 and audited mail search get native shared controls. Existing service-specific panels remain; next pass must address tables, filters, status and remaining pages individually.
- Reuse the existing isolated admin recommendations browser scenario: guest/reader cannot see /odmen shell; authorized GETs /odmen, sessions and recommendations at 390/1440 in light/dark with no JS, geometry and PNG artifacts; revoked role loses access again. Existing revision/rollback/ACL/no-FLOW tests retained. No session revocation or mail read added to browser fixtures.
- Manual screenshots still required before scoring. Support, audience, editorial, surprises, refunds, reader tools and moderation remain to be migrated; do not confuse administrator navigation with moderator queues.

Status: pending CI and visual acceptance; no deployment.
