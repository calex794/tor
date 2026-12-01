# ENOT-UI-MOBILE-01 — shared mobile navigation

H-01/H-03/H-11/H-12; follows #1477 (182b3f87). Previous visual review found a fixed-width logo touching "Мои книги" and the current admin destination outside the horizontal scroll viewport.

- Mobile site header uses a bounded flexible logo, a 12px shared column gap and 44px menu/visible header controls. The direct header logout is retained (required by the existing UI-MOB-01 author acceptance), alongside the native mobile menu's existing CSRF-protected form. At <=360px the authenticated controls move to a separate wrapping row to protect the logo and link targets. Guest/member route visibility and desktop behavior are unchanged.
- At <=800px, admin subpage navigation uses a wrapping two-column grid (three columns from 560px), not horizontal scrolling. Every destination is visible within the navigation container; desktop groups and landing layout are unchanged. More vertical space is an intentional trade-off; no new script or menu semantics.
- Real Chromium/PG auth browser checks guest/member header at 320/390/640, geometry, native menu links and logout visibility; existing real login/registration/ACL/CSP assertions remain. Real no-JS admin fixture checks all link bounds and active destination at 320/390/768/1440, light/dark; existing security and rollback checks remain.
- No changes to routes, ACL, CSP, CSRF, persistence, financial or reader logic. No deployment.
- Candidate: CI and manual screenshot review required. Do not raise visual-readiness scores before review.
