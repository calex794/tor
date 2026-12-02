# ENOT-UI-MOBILE-01 — shared mobile navigation

H-01/H-03/H-11/H-12; follows #1477 (182b3f87). Previous visual review found a fixed-width logo touching "Мои книги" and the current admin destination outside the horizontal scroll viewport.

- Mobile site header uses a bounded flexible logo, a 12px shared column gap and 44px menu/visible header controls. The direct header logout is retained (required by the existing UI-MOB-01 author acceptance), alongside the native mobile menu's existing CSRF-protected form. At <=360px the authenticated controls move to a separate wrapping row to protect the logo and link targets. Guest/member route visibility and desktop behavior are unchanged.
- MATCH-01: at <=800px, account and administrative subpages use a shared native checkbox disclosure. The current section is visible even when the menu is closed. Opening exposes the same links, grouped with no horizontal scrolling. Desktop sidebar and administrative landing remain expanded. The account logout remains directly accessible; author pages retain the signed-in header logout. Native keyboard Space toggles the menu, no new JavaScript or duplicate links.
- Real Chromium/PG auth browser checks guest/member header at 320/390/640, geometry, native menu links and logout visibility; existing real login/registration/ACL/CSP assertions remain. Real no-JS admin fixture checks collapsed label, keyboard opening/closing, all link bounds when opened and active destination at 320/390/768/1440, light/dark. Author fixture verifies collapsed geometry and keyboard access to existing native groups; existing security and rollback checks remain.
- No changes to routes, ACL, CSP, CSRF, persistence, financial or reader logic. No deployment.
- Candidate: CI and manual screenshot review required. Do not raise visual-readiness scores before review.

- MATCH-01 regression: account-line, mail and S037 exchange browsers now open the same actual responsive account menu before navigating. Preserve the existing registration, message, ownership, finance and replay assertions; test the current section both collapsed and revealed. Desktop uses the same links directly.
