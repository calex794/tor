# ADMIN-SHELL-02 — unified administrative workspace

The authorized landing and existing shared admin report pages use the same
two-column SSR shell. A persistent desktop sidebar has eight direct links: Overview, Moderation,
Reports and appeals, Users, Finance, Promotion, Analytics and System.
The active section exposes its existing routes through native SSR links in
a horizontally scrollable tab bar in the work area. Each navigation region
has its own current marker. Compact widths retain the accessible checkbox
disclosure. The sidebar can scroll independently on desktop; the work area
remains fluid. The tab inventory is transitional: consolidated domain
queues will replace the old individual destinations only when ready.
No change to the standalone moderator's menu.

The overview uses the existing private counters for covers, registration
and deletion (including own requests for administrators, excluding them for
moderators). Each read
has a 250ms caller budget; registration and deletion also have database
statement and lock timeouts. Zero and unavailable remain distinct. The
support card remains a link, not an invented count. The release SHA and
four queue actions remain, with shortcuts to existing diagnostics. No new
client script, permissions, routes, or data sources are introduced. The
payout queue and quote reuse the shell after their existing guards.

The seven principal moderation pages and the book decision history views
select the administrative shell only for an administrator flag obtained from
the existing verified session. The standalone moderator workspace, original
queue counters, filters and forms remain intact for moderators. Package cover
moderation retains its existing private account layout. Browser acceptance
revokes only the administrator grant and proves a moderator still has queue
access without administrative navigation. Specialized tools that have not
yet adopted the shared shell remain separate.

Acceptance uses real Chromium (JS disabled, light/dark, 320/390/768/1440),
checks one active section and one current tab when applicable, eight direct links,
no nested sidebar disclosures, stable tab geometry and no horizontal document overflow,
desktop separation, compact keyboard navigation, the actual three moderation counts
(with positive tab badges only),
guest/reader denial and role revocation. No unconditional screenshots.
