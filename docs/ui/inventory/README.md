# ENOT UI inventory

`routes.tsv` covers exact RIL registration bindings, including duplicate handlers on demo/PG modes. `screens.tsv` groups mapped screen types and records provisional visual maturity. `action_review` is an explicit unresolved action disposition, not proof of no UI. `visual-review-20261201.tsv` records first visual sampling and original PNG filenames. Review of a first screen is not complete design acceptance.

`tests/architecture/test_ui_inventory.py` is discovered by existing Repository rules. For every registered route change, update its disposition and screen mapping in the same PR. Do not copy raw user paths/IDs or add runtime RIL coupling. This test does not grant authorization or modify the router.

Next sampling: extend existing account/author/moderator/administrator Chromium journeys to capture previously unsampled registered GET pages from their synthetic fixture sessions. Record exact commit, route, viewport, artifact ID, PNG filename and missing/denied/redirected states. New POST screens need independent real fixture journeys; never mass-submit action routes. Dark theme, keyboard, errors and filled states must be reviewed separately.

Reader capture (candidate): `tools/enot_reader_audit.cjs` runs in the existing authenticated disposable `reader-browser` scenario, at its two viewport sizes. It samples 22 registered GET screens without submitting forms or changing roles. `ENOT_UI_CAPTURE` lines distinguish actual screenshots from redirects, non-HTML responses, errors and exhausted budget. PNG files are collected by the existing reader artifact; capture alone does not update visual review status. Fixture book ID 1 is the existing public test book. Pending CI and manual image review.
