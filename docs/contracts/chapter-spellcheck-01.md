# H-04 / S021 — SPELLCHECK-01 (draft)

Local Russian spelling, not grammar or literary editing. Source dictionary:
LibreOffice Russian Hunspell, pinned dictionary-ru 3.0.0 (146269 entries,
BSD-3-Clause). nspell 2.1.5 and is-buffer 2.0.5 are MIT. Exact source data,
licenses, and upstream blob identities live in assets/vendor/spellcheck.
The static CommonJS bridge wraps original sources without eval, Node runtime,
CDN, runtime npm install or network. No production chapters in tests.

Core: native UTF-16 offsets, Russian word boundaries, Markdown code/link
destination exclusions, per-editor explicit personal word list, bounded
50000-unit text, at most 1500 rendered markers, exact revision and request
witnesses. Suggestions are generated for one word on demand. No automatic
replacement in the worker; no text persistence, requests or content logs.

This first draft deliberately has no active HTTP route or editor hook yet.
Next: serve an immutable same-origin worker bundle (worker CSP connect-src
none), run it only on editable author chapter forms, red wavy mirror aligned
with native textarea including scroll/resize, hover suggestion, right-click
the exact unchanged marked word to apply one suggested replacement with
native undo, ordinary context menu elsewhere, touch/keyboard explicit action,
personal dictionary with account-scoped device storage. Do not send chapter
text to any server for checking. Test real PG/Chromium including long input,
stale suggestions, selection, undo, Markdown and no outbound requests.
Do not merge until the actual browser path passes acceptance.
