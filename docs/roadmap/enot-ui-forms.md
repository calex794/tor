# ENOT-UI-FORM-01 — shared author form roles

Depends on ENOT-UI-SPACE-01 (#1474) and ENOT-UI-TYPE-01 (#1473).

- Author book/chapter editor, file import and package editor reuse shared field grid, label, panel and action roles. Shared native input styles extend to existing SSR classes without renaming identifiers or modifying request payloads.
- Fields: body role (16px at default root), labels 14px, 8px label gap, 44px minimum control height, 16–24px panel padding, 16px grid gap, 12px action gap. Use single column at <=700px; actions wrap at <=660px. Correct the package grid breakpoint (previous rule targeted a different class).
- Covers reuse panel padding and shared submit-button size; cover selection, preview aspect ratios and moderation remain unchanged. Import retains specialized file selector, text editor, disabled actions and distinct confirmation surface. Package list entries keep zero panel padding and their own card density. Checkboxes/radios/hidden inputs are excluded from shared text-input rules.
- Existing real authenticated browser journeys measure actual import fields/actions/panels, package creation field/action/panel and cover panel/upload action. Keep existing functional and ACL tests and screenshots. No publication, price, permission, routes, DB, CSRF, imports or production deployment changes.
- This is not a full admin form migration; admin shell and remaining inventory pages follow after visual acceptance.

Status: pending CI and review of rendered screenshots.
