# UI-SHELL-CONTRACT — 25.12.2026

The RIL/inventory pair lists every registered route disposition, including
166 successful HTML screen types (GET and selected POST result screens).
The existing geometry-only receipts did not require a workspace: a page
with just a header/footer could pass. The last completed main run
51726896025 produced 328/332 geometry pairs, with no reported geometry
violations; two audience screens were missing after REC13 failed.

The exact `shell-contract.tsv` assigns each registered screen a required
family and parent, with explicit reasons for reading, authentication,
operator, moderator, transactional and public exceptions. No wildcard
default allows a new screen to pass as public. Registered collection
captures are authenticated management/owner fixtures; guest/nonowner
variants remain public and need separate behavior checks.

The existing Chromium journeys now emit structural receipts as well as
geometry: actual account/library/admin shell, current menu section, visible
library return to /me, mobile disclosure, role separation, sidebar/content
alignment and legitimate reader isolation. Only geometry and count/boolean
facts are retained, never HTML, cookies, CSRF, user data or actual resource
IDs. The aggregate gate consumes current run artifacts bound to checkout
SHA and run ID. Missing pairs or any observed violation fail full acceptance.
On an intentionally selected subset only, missing pairs are reported and
observed violations still fail. Same-run reattempts replace each lane's
receipt file, not unrelated runs.

The initial audit is deliberately strict: legacy pages may still fail.
Do not declare 166/166, weaken the checks or merge a red PR. Fix all
identified bypasses or document a genuinely distinct, reviewed page role.
The registry represents screen types, not every query/role/state
combination; visual review and empty/populated/error variant testing
remain separate from the structural gate.

Initial remediation: library and friend inbox reuse one SSR shell;
explicit account return, native mobile navigation, shared account grid
tokens and scoped collection creation form. Existing routes, rights,
CSRF and data queries are preserved.

The purchased-package screen /me/library/layers now also uses the exact
same library SSR workspace, active package link, empty-state helper and
optional actor-local totals with the same bounded timeout. The browser
transition test follows this link whenever the feature is enabled.
The shared shell is extracted into library/shell.rs to respect the
existing 600-line Rust source boundary.

The two remaining known library index bypasses, /me/purchases and
/me/library/{id}/saved, now use the same SSR shell as well. The saved
edition index marks the saved shelf as its parent (aria-current=location),
not a fictitious archive-wide menu route. Paid and free reader bodies,
purchase entitlement checks, exact edition links, no-referrer and
pagination remain unchanged. The two index renderers do not request new
database totals: unknown navigation counters are hidden rather than
fabricated as zero. Existing shell capture fixtures cover both screens.

First structural run 51776476403: 195/332 pairs pass, 32 fail across
16 screen types, 105 missing; 87/166 passed both widths. Reader-browser
failed the existing 320px first-card visibility check. Collapse the native
library disclosure by default on mobile (desktop remains expanded);
exercise opening before following links and preserve the original
first-card requirement. Migrate seven administrator report/appeal queues,
manual recommendations, G09 storage audit, three moderation history pages,
both team invitation screens, illustrated chapter creation and the reader
exchange page. Moderator history uses role-specific queue navigation,
not administrator links. Exchange belongs to the acquisition subworkspace.
Existing permissions, actions, CSRF, data and routes are preserved. All
changes still require actual Chromium and integration acceptance.

Second full run 51780030330: 290/332 pairs pass, 30 fail (15 screen
types), 12 missing; 145/166 pass both viewports. RIL and source
formatting pass, Integration CI 22/25. The two interrupted journeys
were deterministic: seven admin menu groups replaced six; the paid
browser fixture did not open the collapsed mobile library menu.
Migrate all fourteen observed management pages to account_workspace
after their existing role/ownership checks; book forms share the existing
account and editor panel components. The actor-scoped mail preview is a
title-only contextual screen with a /mail return, not an author page;
its existing permissions and strict CSP are unchanged. Require all
seven named administrative menu groups and exercise the real mobile
disclosure before the purchase-to-reader journey. Await the next
complete run; no deployment or claim of 166/166.

Third completed run 51789510723 (head bb576a9c): all 166 registered
screens and 332 required Chromium measurements passed, with zero
failures and zero missing receipts. Repository rules, REC feedback
acceptance, and all browser lanes passed. Integration CI 23/25:
demo unit tests reported 634 passed, 2 failed, 3 ignored. Both failures
were whole-document read-only assertions detecting the shared logout
form rather than a book settings form. Keep the read-only invariant:
require exactly one POST in the entire document, explicitly /logout,
and zero POST forms in the account-main editor. Do not waive the final
full CI gate. No production deployment.
