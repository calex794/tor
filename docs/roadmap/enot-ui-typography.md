# ENOT-UI-TYPE-01 / H-01, H-03, H-11 — interface typography

Reason: in the real Chromium inventory the ordinary email-confirmation card used the same 34–46px headline rule as the catalog. At 390px the title occupies three lines; a large presentation heading is not appropriate for a small form.

The common role scale lives in `crates/web/assets/site.css` as rem-based `--tor-type-*` tokens. At default 16px root:
- page 24–30px; compact page 22–28px;
- form/card 22–26px; section 18–22px; small heading 16–18px;
- body/field 16px, label/action 14px, hint 13px;
- work title 24–32px and display/marketing heading 28–40px, distinct from ordinary forms.

Existing component CSS references these roles instead of repeating large headline clamps. Bare headings on older SSR surfaces have low-specificity fallbacks. Appearance variants may use the compact role, not a separate unbounded scale. Reader text, its Markdown heading cascade, private/paid rendering and reading preferences are excluded. Badges, icons, metrics and intentional special-purpose component typography are not globally resized.

No route, schema, auth/CSRF, payment, protected data or CSP changes. The email form wording and deliberately script-minimal page are unchanged. Keep zoom, wrapping and normal document flow; no clipping or forced one-line titles.

Browser acceptance: real anonymous pages in the existing disposable PG Chromium suite, both usual widths, narrow 320px and dark confirmation card, exact computed card size, field and label sizes, no clipping/overflow, long title wrapping and larger root text size. Preserve existing reader and shared-control browser regressions. PNG evidence goes to reader-shots; visually review before accepting. A screenshot classification is not functional acceptance. Other layouts, filled/error states and typography exceptions require continued visual review.

Follow-up acceptance (candidate, separate branch so the first run can finish): independent numeric role checks in the existing real browser journeys of catalog, book (three appearance styles and light/dark), account dashboard, library, author book index/workspace/forms, homepage shelf section and auth dialog. Verify font-size against the approved responsive role, visible nonzero layout, and no title clipping; log measurements without user text. No extra navigation, screenshots or fixture writes. Reader-body font and reading settings remain governed by their existing dedicated acceptance. This supplements, not replaces, full visual inventory review.
