# ENOT UI inventory

`routes.tsv` covers exact RIL registration bindings, including duplicate handlers on demo/PG modes. `screens.tsv` groups mapped screen types and records provisional visual maturity. `action_review` is an explicit unresolved action disposition, not proof of no UI. `visual-review-20261201.tsv` records first visual sampling and original PNG filenames. Review of a first screen is not complete design acceptance.

`tests/architecture/test_ui_inventory.py` is discovered by existing Repository rules. For every registered route change, update its disposition and screen mapping in the same PR. Do not copy raw user paths/IDs or add runtime RIL coupling. This test does not grant authorization or modify the router.

Next sampling: extend existing account/author/moderator/administrator Chromium journeys to capture previously unsampled registered GET pages from their synthetic fixture sessions. Record exact commit, route, viewport, artifact ID, PNG filename and missing/denied/redirected states. New POST screens need independent real fixture journeys; never mass-submit action routes. Dark theme, keyboard, errors and filled states must be reviewed separately.

Reader capture (candidate): `tools/enot_reader_audit.cjs` runs in the existing authenticated disposable `reader-browser` scenario, at its two viewport sizes. It samples 22 registered GET screens without submitting forms or changing roles. `ENOT_UI_CAPTURE` lines distinguish actual screenshots from redirects, non-HTML responses, errors and exhausted budget. PNG files are collected by the existing reader artifact; capture alone does not update visual review status. Fixture book ID 1 is the existing public test book. Pending CI and manual image review.

Role-specific capture (candidate): the same bounded GET-only helper samples 17 author, 8 moderator and 22 administrator screens (47 distinct GET candidates, up to 94 screenshots in one two-width pass). It reuses existing disposable sessions, numeric fixture IDs, existing artifact locations, and the known 3098/3108 loopback servers. It makes no role grants, form submissions or production requests; existing fixture setup remains unchanged. Authentication/feature-gate failures are recorded without a screenshot claim. No new UI reviews until exact artifact images are inspected.

Fixture-specific fourth pass (candidate): 18 previously unreviewed GET screens through actual synthetic reader forms (private collection and personal book/chapter), existing public book actions, blank guest auth forms and display-name profile, existing group invitation and support conversation. Two already reviewed index screens are also sampled populated. Payout quote separately in existing isolated S039 server (test-only quote flag, balances unchanged). GETs may create mandatory audit records: keep the original audit-preserving fixture lifecycle; do not delete or disable audit records to make tests pass. No protected reset codes, actual invitations, production users, or external provider calls are captured. New screenshots are not manual review until inspected. This remains a candidate pending CI.

Fifth capture pass (candidate): 10 remaining types using the existing disposable author/reader fixtures. Four owner package pages use an unpublished draft only. S034 captures the real checkout GET before confirmation; S048 samples the illustrated chapter form on its paid author server; D05 samples the real loaded FREE and PAID historical Layer readers with protected body masked. Team creation uses the already registered synthetic recipient; one invitation is created, captured at 1440/390 and left pending, no accept or external delivery. The observed capture validates exact GET/POST response and route and never logs token URLs. No new runtime changes, no offers or real payments. Other special routes (package storefront, swap, admin detail pages, storage, comment report, mail activation) still require their own fixture evidence.

Sixth capture pass (candidate): eight remaining GET types: actual public storefront, S037 swap form, S036 buyer refund details, four E08 admin-mail details, and S049 free-comment report. The existing PostgreSQL fixtures serve the exact live router over loopback. The admin-mail capture performs one authenticated read per route and resizes the same page twice; assertions explicitly account for two additional append-only audit rows before role/session revocation. Screenshots are saved in a dedicated per-shard artifact, with password inputs masked; no submitted forms, new money movement, credentials or URLs in capture logs. The original security and money assertions remain. Storage and mail activation require separate real feature/loopback transport fixtures. CI pending.

## 21 DECEMBER viewport evidence

`viewport-captures.tsv` pairs each registered screen with desktop and mobile
PNG names from the existing browser journeys. Check a single Integration CI
run with `python3 tools/ui_viewport_coverage.py /path/to/one-run/*.zip`.
Use the reader, public, cover, operator, paid/free, both REC browser lanes
and both ENOT special screen archives together. Only the ZIP directories
are inspected. Both nonempty entries must occur together in an archive.
This measures screenshot availability. It does not certify pixels, roles,
error cases, theme parity or the estimates in `screens.tsv`.

For the chapter order GET use the light chapter actions images captured
before the preview POST. Reading and commerce reports each reuse one
authorized response resized to both widths. Their table headers, keyboard
focus, scroll containment and differences between owner and administrator
columns are checked in Chromium, including denial after administrator
revocation. No account or role is added for these checks.

## On-demand visual evidence

The viewport capture registry records screenshots used for deliberate design review.
Ordinary push/PR checks do not produce these artifacts. For a fresh inventory,
manually dispatch TOR integration CI with `visual_review=true`, or apply the
`visual-review` label to a same-repository PR before its next Integration CI
run. The labeled run reuses the ordinary fixture journeys, not production
accounts or data; forks are excluded. Remove the label after review.
Alternatively run the appropriate dedicated manual visual suite. Capturing
images does not establish visual acceptance and does not deploy to the VPS.
See [browser capture policy](../../infra/browser-capture-policy.md).

### Shared-shell geometry audit

The existing browser journeys measure registered desktop (1440 CSS px) and mobile (390 CSS px) screens before optional screenshot capture. `TOR_SHELL_AUDIT` records the stable scrollbar gutter, horizontal overflow, and shared outer header/footer/content alignment (1 CSS px tolerance). Standalone readers retain their own layout. Measurements are collected on loopback fixture pages only; no new navigation or screenshot capture is enabled.

Download the browser job logs from a single Integration CI run and execute:

```sh
python3 tools/ui_shell_coverage.py path/to/browser-logs/*.log
```

The report distinguishes passed, failed and missing screen/viewport pairs. A missing measurement is not a pass, and a successful CI job alone does not establish full inventory coverage. Inspect geometry failures before accepting the layout; intentional narrow inner forms and reader content are not required to fill the outer shell.


### 29 DECEMBER — visual contract

[UI-VISUAL-CONTRACT-01](ui-visual-contract-20261229.md) defines the common
vertical anchor, heading/panel roles, responsive transitions and acceptance
boundary. All account/library receipts now include vertical geometry, and
all account/library desktop captures also measure seven additional widths
in place. This includes the existing response to a form, without resubmission.
The Python gate uses Node to replay the same rules against each recorded
pass, including all seven samples. Earlier logs lack the required rectangles
and cannot serve as new evidence. No screenshot is implied by a measurement.
This is geometry evidence, not a substitute for current visual review.
