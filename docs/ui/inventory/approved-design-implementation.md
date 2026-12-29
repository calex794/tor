# Approved TOR designs: implementation ledger

## Current target and historical evidence

Use `target_reference` for current implementation and `reference` for the
historical comparison. Targets follow [HOME-V10](../../roadmap/home-v10-implementation.md),
the consolidated references below, and [the shared contract](ui-visual-contract-20261229.md).
AUTHOR-V5 applies to My Books. The owner uses BOOK-V14 for a published book.
Keep the unpublished workspace and the separate chapter and team tools.
A mail preview and a rating form are contextual tasks with their own return
links, never owner workspaces. Changing a target grants no visual sign-off.

## D2 review on 22 December 2026

The [implementation table](approved-design-implementation.tsv) records the first
viewport review at [6eec0d15](https://github.com/calex794/tor/commit/6eec0d151f26ac6543fc17628f03eb41abe3a3dc)
following #2019 and #2021. Join it to [the capture index](viewport-captures.tsv)
by `screen_id` for the two PNG names. Each artifact link points to a single
archive from [Integration CI](https://github.com/calex794/tor/actions/runs/51041794032).
The historical `inventory_status` in [screens.tsv](screens.tsv) stays unchanged.

- `inspected_first_viewport` records a visual check of the first screen on
  desktop and mobile. The review used contact sheets after archive digest
  verification and PNG decoding. The 166 pairs span nine archives.
- `reference` names the design family or shared shell for the route. Some
  captures show empty lists, synthetic covers or masked private fields.
  Below-the-fold content, every role and exact pixel parity remain outside
  this evidence. GitHub retains the captures for a limited time.
- `finding` and `change` identify the targeted corrections. A dash means
  this pass did not select a correction for that screen. Receipt findings
  also use the Rust handlers and browser journeys after the form submission.
  The linked screenshots predate these corrections.

### Catalog, reading and checkout verification

On the 1440 px catalog, the filter sidebar expanded the toolbar row,
leaving a 576 px gap before a single result. The desktop grid now sizes
the toolbar row to its content. The F-02 Chromium path measures the gap
after filtering, including with JavaScript disabled. The narrow layout
keeps its existing filter disclosure.

The library uses **Мои приобретения** consistently. S034 checks the price
with its PC unit, cancellation back to the chapter, unchanged wallet and
purchase count before confirmation, and denial after revocation. S035 checks
the receipt, the actual library route, accessible edition links and both
immutable purchase IDs. The browser captures `d2-acquisitions-{width}.png`
at 320, 390, 768 and 1440 pixels before exercising long titles in the DOM.
The swap receipt has one return link. Use the PR's paid Chromium and
PostgreSQL jobs for these results. The browser fixtures use disposable data.

## Historical baseline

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

## Consolidated remaining-design candidate

Reference files: COLLECTIONS-V1, COLLECTION-V1, CABINET-V5/LIBRARY-V11,
AUTHOR-V5, BOOK-PROPERTIES-V1, PACKAGE-V2 and ADMIN-V1. The existing
166-screen inventory remains the acceptance checklist, not evidence that
every route has passed this revision.

- Collections: native server-side search, all/mine filtering, bounded
  keyset pagination, actual viewer-visible counts, verified basic-cover
  previews and compact creation. No client-side filtering of private data.
- Library: distinguish normal/compact lists from cover cards, including
  narrow screens and long titles.
- Cabinet, author, communication, public profiles, personal books, package,
  book properties and administration: shared component density, controls,
  cover sizing and responsive layout. Keep live routes, forms, CSRF and
  authorization intact.
- Book V14 and reader TOC are included in this consolidated candidate.
  The compact direct-purchase TOC must not alter Layer/archive layout.
  Home/catalogue/search and other previously integrated surfaces still
  require final viewport comparison.

Acceptance requires the existing PostgreSQL/route checks and browser
visual pass on the combined head; do not mark historical screenshots
as acceptance of the new CSS. No production rollout is implied.

## BOOK-PROPERTIES-V1 cover follow-up

Source: approved 19 December `TOR_book_properties_v1.html`, `TOR_book_preview_v14.html`, and `TOR_author_v5.html`. Use the real property section navigation and the 2:3 preview alongside the native file chooser/status; retain existing multipart/CSRF, paste, Rulate import, processing, and moderation. Remove the separate lower cover-management card from the legacy draft workspace, retaining a link in its existing settings group. Use the existing public-cover slot projection instead of the latest job to render the approved cover in that workspace. The public owner book page retains the actual V14 TOC, properties, statistics, and text-issues links; draft/restricted book management and legacy route compatibility remain. No database or permission changes. Exact-head browser and integration acceptance required before deployment; this is not evidence of full pixel parity for all seven property sections.
