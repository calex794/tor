# PROFILE-CLEANUP-01 — anti-duplication acceptance

Reference: TOR_cabinet_v5_library_v11.html, approved cabinet/library mockup from 19 December.
One workspace, one navigation, one primary heading. The overview is actor-scoped activity, not a second menu. A label and single number must not become separate large cards. Empty activity panels do not occupy space. Native disclosures retain detailed achievements without forcing them onto the first screen.

- Repository rules: `tests/architecture/test_account_overview_contract.py` compares actual HTML navigation destinations and headings, ignoring CSS class names and normalizing query/hash/trailing slash for section routes. Unconditional section shortcuts in the overview template fail. The test includes deliberately bad templates.
- Integration CI: `tools/account_line_browser.cjs` invokes `tools/account_overview_contract.cjs` on actual authenticated /me at 320, 390, 768, 1024, 1366, 1440 and 1920 px. It checks visible DOM, repeated menu/section destinations, redundant/duplicate headings, empty panels and stacked simple counters. Negative fixtures and positive controls exercise the detector.
- Narrow contextual exceptions: one library fallback only if no real resume, chapter update destinations only when counts are positive, one inbox action only with real replies. No blanket route/class whitelist. No change to session, entitlement, CSRF or privacy.
- Scope is the overview; do not indiscriminately ban contextual links on other workspace pages. General visual quality and semantic paraphrases still need review. The detector is deterministic, not a subjective design classifier.
