# MAIL 5b — canonical registration preparation and final start

This draft combines the exact canonical dispatcher #1367 and independent account proof/source #1381. It is not a second dispatcher. The generic preparation API cannot prepare a registration message without its distinct proof. The registration preparation port uses the same quota/cost guard, exact DispatchGrant, account-first locks, profile identity, reservation and feedback marker. It invokes the account-owned SQL proof port in the existing preparation transaction, rolling back both proof and marker on failure. The prepared witness holds only the proof digest and non-reused mailbox revision.

The final database send-start check now also requires the exact unconsumed, unexpired proof, current mailbox digest/revision, live signup source, reservation generation, captured recipient/IP/key binding, and the same marker and activation checks. A changed mailbox or source cannot reach the single-use SMTP start boundary. Disposable PostgreSQL tests extend the existing real dispatch-activation fixture, covering uncharged, generic bypass, stale revision, duplicate proof, valid start and invalidation after preparation.

No new worker, queue polling, HTTP confirmation route, automatic source selection or activation is installed. The canonical worker still claims password reset only. Before enabling registration, wire the terminal accounting and message composition ports, the trusted registration source/producer, fragment-based proof entry and final HTTP authorization. No real mail or deployment.

Merge only after #1367, #1381 and other dependent canonical lifecycle branches are accepted and the integrated head passes all CI. Retarget to the current accepted common implementation before merge.

## Terminal outcome

Preparation provides an opaque registration completion reference with the exact claim, durable marker, activation digest and proof digest/revision. It has no send authority. The common feedback repository finalizes the exact charged attempt under account-first and quota/feedback locks, independent of subsequent activation changes. Accepted/uncertain preserves the proof; failed/cancelled removes only the exact unverified proof. If account invalidation or successful confirmation already changed the proof, finalization still records the exact outcome without touching another proof or verified ownership. A receipt uses the same conflict-safe binding as reset. The charged ledger is never refunded; duplicate terminal completion is refused. Lease expiry remains fail-closed and recovery remains uncertain.

Disposable live-grant tests cover accepted, ambiguous, failed, cancelled after address change, wrong identity, duplicate terminal completion, proof retention/revocation, provider receipt and reservation preservation. The worker's registration source and invocation of this port remain unwired until their own acceptance.

## Message composition

Registration uses the same validated operator-configured HTTPS origin, base64url proof syntax and fixed Postbox MIME transport as password recovery. A separate fixed Russian subject/body uses /confirm-email#proof, with no query token, private account data or arbitrary URL. The fragment must be removed client-side and submitted only by an authenticated, CSRF-protected explicit confirmation action. The 30-minute lifetime is still owned by PostgreSQL, not the template. Unit tests cover the distinct path, invalid proof, recipient and marker. No route or caller is installed yet; never send this template before HTTP acceptance.

## HTTP confirmation

The fixed /confirm-email GET serves an inert, account-data-free isolated page, including for cross-site mail-link navigations where Strict cookies are absent. It does not resolve or consume a proof. Its only script strips the fragment and fills a manual confirmation form. No shared application layout, analytics, storage, automatic POST or URL/query token is used. A same-origin explicit POST requires CSRF, a live account session, account/IP rate limits and a canonical proof; the account repository rechecks the exact session under account-first locks in the same transaction as proof consumption. The page never reveals mailbox/identity, echoes proof or changes login state. Anonymous users must log in and reopen the original email link. Existing Strict cookie policy is unchanged. The endpoint is not a request/resend or SMTP activation mechanism.

HTTP acceptance extends the existing A-07 disposable PostgreSQL target, already selected by both required integration and standalone PG workflows. It covers inert GET, response isolation, manual fragment script, missing/wrong session, foreign Origin, CSRF, invalid/expired proof, concurrent one-use confirmation and preservation of the live login session. Test seeds are never exposed by production routes.
