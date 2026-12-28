# ENOT-UI-SPACE-01 — shared interface spacing and controls

Stacked on ENOT-UI-TYPE-01; first bounded implementation, not a declaration of full UI acceptance.

## Problem

The existing mobile rule `.me-page .ui-page-header { flex-direction: column; }` changes the main axis. The independently duplicated `flex: 1 1 360px` on title copy in import, covers and packages therefore becomes a vertical size. This is the source of the large blank area between the description and next action/section in the visual inventory. It is not a reader-content setting.

## Shared roles

The spacing scale lives next to typography in site.css: 4 / 8 / 12 / 16 / 20 / 24 / 32 CSS px, ordinary control minimum height 44px, compact 40px, prominent 48px, adaptive panel padding 16–24px. Use tokens for common header, account layout, author forms, empty states and auth modal/card. Do not globally resize native checkbox/radio, icon-only controls, metric labels, book covers or reader settings; retain intentional compact/special component overrides and appearance density choices. The auth mascot has its own layout.

The shared modifier `.ui-page-header--stackable` keeps an optional action and text in a wrapping horizontal layout on desktop. At <=680px it stacks in normal flow with an auto flex basis, 12px gap and full-width standard actions. The four existing owner templates (import, covers, package list, package creation) use it; their three copies of the 360px rule are removed. A new page using this component must not restore a fixed vertical basis.

## Acceptance

- Extend the existing shared-control visual checks: actual computed 16px fields, 14px action, >=44px normal control, preserve focus, contrast and disabled hover checks. These component fixtures are not a functional permission test.
- On actual authenticated import, cover and both package pages, verify narrow header flex basis, measured gaps, visible next section, no clipping/overflow; preserve all existing form behavior and ACL checks. Package capture is GET-only using the already authenticated author fixture. Log numeric geometry and keep PNG in existing artifacts.
- Inspect 390px/1440px captures (import/cover light and dark) against the original inventory. No blanket increase in visual scores until corresponding screenshots are reviewed.
- No changes to routes, database, form action, publication, ACL/CSRF, payment, reader content or production deployment. Remaining technical P0/P1 pages need semantic layout and proper controls, not just new spacing tokens.

Status: candidate pending CI and review on final SHA.
