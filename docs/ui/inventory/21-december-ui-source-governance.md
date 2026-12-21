# 21 DECEMBER - UI source governance, first slice

This is a repository-only candidate for UI-01 and the stylesheet-link part of
UI-02. It reuses Repository rules' existing architecture test discovery.
No additional workflow, package dependency, production stylesheet or HTML
renderer is changed.

## Ownership and delivery

The inventory `stylesheet-owners.json` records 19 physical web CSS sources,
three served URLs, and the exact ordered 17-member site-ui bundle. The
standalone FALLBACK stylesheet belongs to the separate signed release and is
not part of this web bundle. Adding a source or changing assembly order now
requires a reviewed inventory change. The two shared shells link site.css
then site-ui.css once. Optional surprise CSS remains separate.

## Existing exceptions

A source scan at base bcfc24ef found no literal @import or empty CSS blocks.
Ten existing !important declarations are recorded by file, property and value.
This is a narrow grandfathered ceiling, not a new approval for all overrides.
Removal is permitted; additions require deliberate review. Hidden controls,
reduced motion and carousel behavior must not be changed without browser
regression checks. The two legacy library-card overrides warrant separate
inspection rather than unconditional deletion.

## Acceptance boundary

The lexical and ownership gate does not pretend to be a full CSS grammar or
cascade analyzer. Complete UI-01 still requires parser-backed syntax checks,
duplicate declarations, repeated blocks, and reviewed cascade conflicts,
including legitimate media/theme/state overrides. Complete UI-02 requires
rendered HTML semantics, shared components, JavaScript hooks and CSP checks.
UI-03/04 require current real-browser geometry, themes, accessibility and
approved-design visual evidence. Existing green CI is not proof of those.
No new layout, feature, production change or VPS action is authorized here.

## Second slice: parser and template diagnostics

The existing rules job now uses an isolated Python environment with
tinycss2 and webencodings pinned to the PyPI wheel SHA-256 digests. No
runtime dependency or extra CI workflow. Eight synthetic parser fixtures
cover malformed declarations, exact duplicates, repeated blocks, cascade
context, nested values, selector groups and custom properties.

The full ordered bundle is parsed and reports structural syntax errors,
same-block identical declarations, repeated blocks, and repeated/overridden
properties across matching selectors in matching at-rule contexts. Syntax
errors fail the step. The other categories are review candidates, not an
authorization to remove CSS or an assertion of semantic redundancy.
The low-level parser does not validate every browser-specific property
or value or prove the computed cascade. Browser acceptance remains required.

The 35 source templates are checked for literal duplicate IDs/attributes,
inline script bodies/event attributes, reviewed external script paths and
inline style owners. Existing operator inline styles and script owners
are retained; no CSP relaxation. Rendered fragments and conditional roles
still require Chromium evidence. No CSS or HTML runtime changes yet.

Wheel metadata: https://pypi.org/pypi/tinycss2/1.5.1/json and
https://pypi.org/pypi/webencodings/0.5.1/json.
