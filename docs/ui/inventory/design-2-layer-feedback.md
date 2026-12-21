# DESIGN 2 — D2-02 Layer feedback core (D/E + I candidate)

Base: 51fc70a262fdefead9e9b85ff02166b48ed8b3c3. D-05/S031 and E-07/S009 semantics, without any grant or checkout change.
Plan: https://app.notion.com/p/43d32a84beec8127805ccfb7f8bc8b21

This additive migration and commerce repository are a separate integration
candidate; no HTTP routes are exposed yet. The user approved package-specific
feedback. Proposed implementation defaults follow the existing collection
model: active eligible signed-in accounts (not verified buyers only), one
editable rating 1–5 per stable layer, last 50 active comments, 2000 characters,
43-character idempotency key and five new comments per actor per minute.
Authors and the package owner may soft-delete; replay cannot resurrect a
deleted comment. Owner ratings are not excluded by this initial policy.

Read eligibility mirrors public storefront book visibility, with an active
owner and current offer required. Guest/revoked digest sees BASIC only.
Live actor and session are required in every mutation; locks serialize
the per-actor cap and layer status change. Age/book visibility predicates
are evaluated in the write transaction and each read statement. No claim
of cross-transaction revocation linearizability beyond these guards.
Comment text is user-generated; it does not contain server-supplied book
details or private roster data. Author names that expose the account email
are redacted. HTML escaping belongs to the future renderer.

New migration only, no modification of historic SQLx migrations. No writes
to purchase, term, wallet, ledger, chapter or entitlement tables.
Disposable existing D-05 test target includes actual rating, replay,
soft deletion, actor/session isolation, visibility and age right changes,
rate cap, and unchanged wallet/term/ledger assertions.

Remaining: exact-head CI and migration validation, then H/I native forms,
body caps, CSRF/Origin, route registry and EDGE, actual PG/HTTP and Chromium
click tests, independent package rating on profile/home cards, moderation
UI. No production activation before full integrated acceptance.

## H/I candidate: native package feedback page
Applied 13 observed Rustfmt hunks from the previous preflight. Existing
storefront GET reads feedback independently; failure does not fabricate a
zero score. A separate POST /layers/{layer_id}/feedback supports exactly
rate, comment or delete with strict fields, bounded form body, live session,
Origin and CSRF; the same scoped repository verifies visibility and actor.
No checkout flag dependency and no financial or entitlement mutation.
Server-rendered star radio inputs, comment text and author names escaped,
native owner/author moderation, guest read-only surface. Route 494 added
without renumbering existing passports; RIL policy, negative guard tests,
UI route inventory and exact Nginx allowlist shape updated together. The
existing disposable D-05 storefront HTTP fixture now exercises actual
rating and comment POST, missing Origin denial, escaping, non-owner denial,
deletion; repository tests remain the deeper session/age and cap evidence.
Exact-head formatting, compilation, PG, EDGE and Chromium still required.
Package rating propagation to profile and home cards remains open.

## SQLx / feature-boundary repair
Initial integrated candidate 88b594cd passed standalone EDGE and PERF-STATIC.
Disposable VM build exposed two SQLx 0.9 E0277 errors for runtime-built
statements. Both statements now use shared literal-only compile-time
concatenation; user input remains bound parameters. No AssertSqlSafe
exception, no SQLx or feature-boundary guard weakened. Feedback read
values moved from the repository into commerce domain DTOs; HTML rendering
depends on domain data, not a repository. Applied all observed Rustfmt
hunks. Compilation, full PG/HTTP and browser acceptance remain pending.

## Public card rating and route fingerprint repair
The last candidate passed actual Rust production build and standalone EDGE;
the RIL/EDGE count assertions still expected the old 494 pairs, 497 bindings,
490 admitted. The registry now has 495 / 498 / 491, with the same 65
families. Update only those exact counts, preserving mutation checks.
The disposable VM refused first start because an existing web listener was
present. Do not bypass the clean-host check or claim recovery acceptance.
A fresh VM on the next candidate must pass the unchanged deployment checks.

Homepage cards obtain independent rating summaries only for the already
selected, viewer-filtered package IDs (at most eight, reusable cap 12).
One optional read-only SQL batch repeats the BASIC public storefront gate;
no N+1, no change to package ordering, book access or title selection.
The batch runs concurrently with the cover lookup under the same existing
optional-work deadline (at most 30ms), not after it. Missing votes,
unavailable feedback schema or timeout leave the base card intact, without
a synthetic zero score. Existing D-05 tests now check empty/duplicate/cap,
real average, hidden package and age exclusion; unit tests check rated and
unrated card rendering. Profile ratings can reuse this bounded projection
after integration with #2017. Exact-head tests not yet confirmed.
