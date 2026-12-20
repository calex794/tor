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
