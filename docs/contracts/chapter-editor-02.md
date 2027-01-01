# H-04 / B-03 / S021 — CHAPTER-EDITOR-02

Approved compact author chapter editor. Creation and editing use native
label/input associations inside the control frame. The readonly number and
paid title remain readonly; free/paid/delayed selection, revision CAS,
form field names, CSRF, owner and server publishing policy do not change.
The chapter body retains the native textarea with its own scrolling and
resizing. Only the single upper chapter navigation remains; clickable
chapter/book headings have no permanent underline. The body counter is
local, follows the native UTF-16 maxlength (50,000), and does not change
form values or issue requests. The static maximum remains visible without JS.

Existing PostgreSQL/Chromium author scenarios verify actual saves, next/previous
navigation, last chapter opens a blank creation form, label geometry,
desktop/mobile themes, initial/edited/limit counter and unchanged form data.
Russian dictionary, hover suggestions and right-click replacement belong to
SPELLCHECK-01, not this presentation-only change.

The authenticated editor enables only the dedicated SRI-pinned script through
an exact versioned appearance asset variant. Its CSP retains default-src none,
connect-src none and same-origin form actions; denied responses remain
script-free. The local script also activates the previously blocked unsaved
change guard. No other private page receives this permission.
