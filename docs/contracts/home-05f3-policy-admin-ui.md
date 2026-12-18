# HOME-05F3 — native administrative policy workspace

Route: GET/POST /odmen/promotion/home, linked from the existing admin
dashboard and sidebar. The page uses the existing private admin shell,
server-rendered forms and no new client script. An explicit notice says
the stored revision is staged: the public homepage still uses the default
until F4. The paid quota is fixed at zero.

GET resolves the live administrator before and after the database read.
The current revision and at most twenty older revisions are read under one
repeatable-read snapshot. Older pages use a positive revision cursor, no
offset scans. The raw idempotency hash is never rendered. Actor ID and
escaped timestamp are visible only in this authorized workspace.

POST requires same-origin and the existing CSRF token. A new revision uses
the expected revision and fresh generated command key; a restore carries
only the historical revision, never client-supplied historical values.
The domain and SQL constraints enforce cross-field ranges. Conflict 409 and
validation 422 display a native error screen with a link back to the
current policy. Successful writes use POST/redirect/GET. Revoked actors
cannot retry. The underlying F2 transaction remains authoritative.

Tests: typed command validation, HTML revision/escaping/native form checks,
snapshot history cursor, real PostgreSQL HTTP requests covering guest and
reader denial, cross-origin and CSRF rejection, save, stale conflict,
restore, no-store/noindex and role revocation. Current CI pending.

F4 must wire a single policy snapshot to the request, preserve the
existing source/spacing bounds and fail closed on missing/invalid settings.
Do not enable it or merge to main before the distribution regression in
HOME-05E2B2 and full stack acceptance are resolved.
