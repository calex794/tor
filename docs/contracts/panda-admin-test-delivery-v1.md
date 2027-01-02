# CORE-003 / F60 — first authorized Admin test handoff

Extends the existing reference-only ledger and F56 contacts. A channel is
paused by default; a category is off by default; no row is no consent.
Preferences are bound to an exact bot and non-reused binding revision.
Only immediate delivery of the fixed, non-sensitive synthetic test message
is supported here. Digest timing, IANA time zones, UI and authenticated
CAS mutations remain separate F60 slices.

The trusted test grant transaction locks the current active account and
administrator role using the existing authority lock, then the stream,
binding, private contact, pause/category settings, source and exact lease.
The only accepted source is a fresh PandaAdminTestNotification event
for that user, with empty payload and at most 15 minutes of relevance.
The destination is derived from the verified contact, not a request.
The ledger handoff and attempt are atomic; no network within the transaction.
The future repository must fence the credential before calling and commit
before returning a fixed text grant. No arbitrary event, text or production
grant is available. The deliberately conservative test budget of one
handoff per bot per minute is provisional, not the production Telegram quota.

Admin enrollment remains disabled by the existing F56 rules until the
password-backed step-up adapter is integrated. Fixtures insert synthetic
bindings only inside a rolled-back disposable PG transaction.
No new web routes, actual producer, bot execution or deployment yet.
The next slice connects claim/begin/record on the existing private Unix
listener, adds exact receipt revision and protected moved evidence, and
tests the end-to-end wire contract with PostgreSQL.

Rollback: disable the future dispatcher, keep additive tables and attempts.
No original migration edited, no secrets, real destinations or source text.

## Private HTTP slice

The existing opt-in Unix listener now accepts the three exact delivery routes.
It shares the inbox bearer, bounded semaphore, deadline, body limit and
transactional credential fence. Only the Admin test profile may claim or
record. Begin derives a fixed synthetic text and a verified destination after
committing the existing grant transaction. No arbitrary recipient or text.
A moved receipt stores only a domain-separated HMAC of the target and exact
attempt using the current envelope key; the raw target is not persisted or
used for future delivery. After key rotation an old moved replay fails closed;
explicit identity verification remains necessary. No producer, Admin step-up
or deployment yet.

The existing registered disposable Unix-socket PG test suite now exercises
wrong credentials and scope, paused consent, injected text, one grant, an
exact moved replay after opt-out, a changed binding or target, no change to
contact destination, empty queue and key revocation.
