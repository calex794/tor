# Approved TOR designs: implementation ledger

Base: d8008d85d6a53845c803888b9b46376e5d017aa8. All sixteen design families are agreed. The separate TSV maps every one of the 166 inventory rows to a work package; it does not mark untested screens accepted.

- P1 public: collection detail and package presentation in this commit. Collection index/pickers, full card metadata, profile shelves, public teams and real package rating/comments still need work. Do not expose private teams without a public visibility policy.
- P2 site/account/translator/reader: reuse merged #1986, #1993, #1999. Keep V14 as the workspace; no duplicate editor landing. Properties, library V11, native reader variants and secondary forms require live comparison.
- P3 communication/commerce/auth/personal books: use accepted shell, reader and form components. Seven mail routes and seven personal-book routes are not independently approved designs.
- P4 moderation/admin/operator: use approved shells and existing permission gates; do not load all analytics on landing. Distinguish stale/unavailable data from zero.
- Acceptance: native integration, visual comparison across roles, allowed ages, empty/error, light/dark, keyboard and responsive, plus security and bounded query/load checks.

The first slice uses one bounded collection metadata query with live age/visibility gates. Package checkout fields, confirmation, idempotency and price representation are unchanged. Neither full parity nor runtime acceptance is claimed. No merge or deploy authorized.

## Integrated release candidate, 20 December
The candidate combines #2000 and #2001 from the same main base without overlapping files. It also adds the native collection index/selection layout and public profile header, bounded owner-book shelf (live catalogue session/age authority) and public-only collection shelf. Unavailable data is not zero. Collection owner name redaction and cover slot predicates follow existing authorities. Tests are candidates until exact-head CI succeeds.
Public team membership, collaborative project lists, package-native ratings/comments, full library history and other missing read models remain pending. Do not infer public team visibility from private membership. No fabricated numbers, financial changes, main merge or VPS deployment.

### Second integrated slice
- Apply exact Rustfmt corrections from the first integrated preflight. Reuse the bounded public offer and basic-visible-book contract for a creator package shelf, honoring the existing layer page switch. No synthetic package rating, no exposure of paid text.
- Private personal-book list, editor, chapter list and reader use the shared responsive panel and form components. Existing no-store/noindex, owner-only checks, routes and CSRF are unchanged. Existing PostgreSQL HTTP tests gain markup and privacy assertions.
- Package ratings, team publication policy and full visual acceptance are still open. No new migration or main/VPS operation in this slice.
