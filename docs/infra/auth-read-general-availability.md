# AUTH-READ — default availability for all owners

The one-book pilot remains supported for isolated acceptance, but is no
longer the only possible admission. A separately reviewed, validated,
enforced database scope (books_guest_read_general_scope) admits the ordinary
owner settings and initial creation form for every eligible owner. No
per-book environment flag is necessary in general mode. Existing and new
books default to open; never mass-update a book or change prices.

The startup probe checks the exact PG18 catalog expression, not a name,
and refuses an invalid marker or unavailable verified runtime. The existing
secure/authenticated PostgreSQL, FREE source, prepared guest prefix and
chapter SEO workers, PACK reader and chapter SEO publication prerequisites
remain. A previously automatic guest-prefix worker counts as ready if
its actual preparation succeeds; an explicit stop does not. The HTTP
creation adapter checks the general capability and existing live session,
CSRF and owner admission; the B transaction rechecks the exact scope.
Ordinary pending-moderation drafts can be edited by their live owner.
No request supplies a scope ID or executes DDL.

## One-time operational transition (not part of an ordinary app release)

1. Accept exact current main 100k, HTTP, Chromium and general-scope matrix,
   real private provider/cache/90-second URL expiry and installed root
   rollback interlock, backups and recovery evidence. Verify current
   runtime settings and actual workers. Keep TOR_GUEST_READING_PILOT_BOOK_ID
   absent or 0. No automatic application migration removes the fence.
2. Stage and deploy the compatible binary with the closed scope intact.
   A general scope must only be installed after live prerequisites pass.
3. Under the existing release lock, after stopping all serving/worker
   processes, run the reviewed ops/auth-read-general-scope.sql with
   PostgreSQL migration privileges (psql -X -v ON_ERROR_STOP=1). The old
   closed constraint must be exact and validated. The transaction adds
   the exact new constraint before dropping the old one; no book data is
   rewritten. Restart the compatible service and verify readiness and the
   actual UI/owner CAS. If readiness fails, while all books are still
   open run the reviewed close script before restarting the old scope.
4. Verify one owner-selected restriction and reversal using an eligible
   noncritical book, logged-out preview and authenticated full reading.
   Default availability is for all owners; restricting a book remains
   an explicit audited action.

## Recovery

The existing root rollback interlock deliberately refuses automatic
executable restore without the original closed constraint; it stops the
service rather than risk exposing restricted text. This package does not
replace the separately installed root executor or claim safe automatic
rollback to an arbitrary prior version. Before activation, confirm this
operational tradeoff and compatible recovery procedure. For ordinary
return to closed scope, owners explicitly reopen their restricted books
with the compatible editor (preserving audit). The close SQL validates
the original closed constraint before dropping the general marker; any
remaining restricted book aborts the transaction. No silent mass opening.

The isolated PG18/MinIO matrix retains the existing pilot checks and also
executes the exact two SQL scripts, rejects invalid scope and unavailable
runtime, tests default-open and explicit restricted creation, edits more
than one book, checks guest denial, refuses premature close, and restores
the original fence. No production DDL or runtime configuration is changed
by CI.
