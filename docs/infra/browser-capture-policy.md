# Browser acceptance: no unassessed screenshots

Ordinary PR and main CI must validate real Chromium behavior, SQL-backed
contracts, HTTP and ACL, geometry, overflow, responsive layout and computed
CSS. No image may become a release prerequisite merely because a script
saved it. Diagnostic data and performance JSON remain available.

- Remove image-only outputs from functional REC/FLOW tests, including inline
  base64 previews. Check the actual DOM and bounding boxes instead.
- Keep raster A/B checks that compare image hashes (client_perf_assets_ab).
  They test rendering parity, not the availability of a screenshot artifact.
- Keep failure-only diagnostics best effort, without replacing the original
  failure by a capture error.
- Explicit design review is separate: dispatch the visual-smoke, reader
  visual or cover-browser workflow manually, or explicitly select
  `visual_review=true` when dispatching Integration CI / PostgreSQL REC13 /
  PostgreSQL runtime / paid S3 grant end-to-end. An explicitly labeled
  `visual-review` same-repository PR can also capture registered images in its
  next normal Integration CI run; apply the label before pushing the candidate.
  Ordinary PRs, forks, pushes and schedules do not capture review images.
  Local visual review can opt in using TOR_VISUAL_REVIEW=1. The helper checks
  the event and label independently. Only existing disposable fixture pages
  and existing masking rules are used. Remove the label after the requested
  review. The same shared functional assertions still run in either mode.
- Do not silently report a captured image when only layout was checked.

Architecture tests reject new unclassified screenshot calls. Do not remove
functional checks, visual parity comparisons, fixture isolation, private
content masking or numeric evidence when removing raster-only output.
This change does not install or activate any production code.
