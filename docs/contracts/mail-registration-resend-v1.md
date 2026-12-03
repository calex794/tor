# MAIL-AUTH-04 — explicit resend of account email confirmation

04a is a separate staged account-source candidate on #1423. Initial signup
remains unchanged. The source supports an active signed-in account even if
its original signup evidence expired or never existed. Trusted composition
must derive recipient/IP/key binding from the exact current account and
verified ingress peer; the browser never supplies an event ID, digest or
recipient. Recheck account, mailbox revision/digest, session and unverified
ownership under account-first locking. The provisional source cooldown is
120 seconds, the request lifetime 10 minutes, one live reference per account.
These are additional request protections, not an increase to existing
registration quotas (3 per recipient and 10 per IP per rolling day).
Retain only keyed evidence, no raw recipient/IP or proof. Unique non-reused
sequence event IDs cannot equal the recipient ID; initial queue identity
remains distinct. Replacements, expiry, mailbox/state changes and verified
ownership deny old source resolution. Cleanup shares bounded account retention.

At the 04a source-only stage the source was not exposed in HTTP and the worker
could not claim it. Section 04b below supersedes that limitation for internal
worker composition. No HTTP entrypoint yet; do not enqueue references manually. Tests in the existing
disposable PostgreSQL registration target exercise concurrent requests,
foreign session/candidate, distinct events, exact acknowledgement, restart,
expiry/cleanup, preserved existing proof, verified refusal, mailbox
change-away-and-back and revoked session. No real mail or provider contact.

04b: connect the exact source to the existing shared dispatch; explicitly
supersede pending initial/replaced events without losing prior usable
proofs on request. Charge the same quotas and recheck the newest source,
revision, recipient/IP/key binding and launch fence in the reservation,
atomic replacement proof preparation, final send-start and completion.
Replacement must happen only inside a charged correlation transaction,
and never overwrite verified ownership or mint a new proof twice for one
attempt. Test stale/uncertain/failed and concurrent send-start outcomes.

04c: authenticated same-origin/CSRF/rate-limited POST, account page action,
accurate deferred/unavailable status and browser+PG+SMTPS acceptance.
No resend by arbitrary email address and no account enumeration. Use the
existing confirmation link/manual form. Do not enable delivery before
combined CI and operator acceptance. No new application flag or provider.

## 04b — common dispatch admission

Conservative first rollout: an existing unexpired or verified ownership proof
blocks a resend request. A lost but still potentially deliverable code remains
valid for its original 30-minute lifetime; do not invalidate it merely to
resend. A fresh request after expiry can replace only an expired unverified
proof, atomically in the existing charged correlation transaction. The new
request permanently supersedes the original signup source, retaining its
captured evidence until normal retention. A separate security-invoker source
view binds the exact initial or resend event, mailbox revision, key binding,
recipient/IP evidence and expiry. Live reservation, proof preparation and final
send-start share that view; terminal completion remains bound to its original
charged attempt independent of later source changes. The same worker and
registration purpose select up to 100 combined references per handoff pass,
prioritizing explicit requests. No quota increase, new flag or new sender.
Existing migration checksums are unchanged. The real dispatch-grant PG fixture
now covers expired-proof replacement for accepted, uncertain and failed
outcomes. New HTTP/UI and end-to-end loopback acceptance remain outstanding.

## 04c — account action and abuse limits

The account home renders a private server-derived status; a verified mailbox
has no confirmation or resend action in the returned HTML. The ready state
shows a POST-only button when the existing managed runtime and registration
selections are present. A pending request or still-valid code suppresses
that button; revisit the page to refresh state. A stale tab cannot bypass
session, Origin/CSRF, distributed HTTP throttling, exact account/mailbox,
120-second request cooldown and existing charged 3/recipient and 10/IP per
24-hour registration quotas. The form carries only CSRF, never a recipient.
The response means a durable request, not successful delivery. Actual
SMTP remains operator-gated. Test-only HTTP fixture submits 50 requests,
asserts one source and no transport side effects, verifies the account via
the existing confirmation route, checks the button is absent and stale
POST cannot create a new request. Full SMTP integration remains to verify.
