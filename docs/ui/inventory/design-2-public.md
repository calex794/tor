# DESIGN 2 — D2-02 public surfaces (first candidate)

Base: 51fc70a262fdefead9e9b85ff02166b48ed8b3c3. S009/E-07, S014/E-05, S031/D-05, H.
Plan: https://app.notion.com/p/43d32a84beec8127805ccfb7f8bc8b21

Public profile collection cards use actual viewer-eligible book counts,
two representative books and independent existing collection ratings.
Maximum 12 explicitly public non-deleted collections. Live session and
age authority are resolved in the same SQL statement; absent/revoked
sessions see BASIC only. Package cards use current offer PC price,
term and BASIC-visible book count (labelled as such, not an entitlement).
One deduplicated batch of up to 72 confirmed public cover IDs for the
three shelves. No new routes, migration, purchase or entitlement writes.

Extended existing disposable S009/S031 PG HTTP and renderer unit tests:
age changes, private collection/team exclusion, draft/deleted visibility,
actual rating and price. Exact-head CI and browser comparison pending.

Current S026/S027/S028 team tables have no public visibility field and
PgTeamBooks::view explicitly limits linked titles to members/owner.
Team-to-book association and book ACL rows are not consent to publish
team membership. Keep the roster private. Follow-up policy proposal:
explicit publication, default private, public credits independently
authorized; review B/I contract before schema and route changes.
Package-native feedback still requires its own domain storage, rate limits,
authorization and moderation. Do not borrow ratings from books.
