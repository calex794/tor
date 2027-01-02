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

The immutable versioned same-origin worker is served through the existing
appearance asset route. The editor enables only its exact SRI-pinned client
and worker-src self, with connect-src none. The worker response independently
denies connections, imports and nested workers. The browser checks a native
textarea; a noninteractive transparent text mirror paints red wavy underlines
and tracks scroll/resize/font geometry. Hover requests ranked candidates;
right-click on a current marked word selects the first candidate with native
insertText/undo, never rewriting an obsolete range. If no candidate is known
yet, explicit right-click may request it; stale pointer or edit cancels the
pending correction. Normal context menu elsewhere is untouched. Touch and
keyboard use the explicit caret-word button and choice.

Explicit personal words (up to 256, removable) are stored by account on the
current device; another 256 can be skipped for this page only. No detected
errors or chapter text are persisted, sent to a spelling service or logged.
Toggle off stops the worker and leaves native save untouched. The full
browser test uses real authenticated PostgreSQL chapter creation on desktop
and mobile, actual dictionary and CSP, native undo, explicit personal words,
stale suggestions, a near-limit text and no outgoing requests during checks.
Do not merge until the actual browser path passes acceptance. Depends on
CHAPTER-EDITOR-02 (#2202), with both branch histories retained.
