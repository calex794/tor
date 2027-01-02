# F56 — shared binding and two-sided challenge (database stage)

Sources: F56 functional register, TOR account email ownership
(migration 202999100500, accounts repositories/email_ownership.rs) and
authority.rs. Reused the digest-only proof and account/session lock order.
Depends on TOR #2192/#2194; no public/private HTTP handlers yet.

One active identity per user and per Telegram user within an environment.
Separate bot contacts; explicit confirmation for another bot reuses the
exact binding revision. A contact alone grants no consent, roles, login
session or authority. Test and production remain separate.

Trusted TOR calls issue with a random 32-byte challenge digest and
exactly one verified origin (web session digest or private Telegram
actor). Opening a URL has no side effects; attach is an explicit action
that fixes the opposite candidate. The original browser session and
Telegram user are immutable. Confirm requires the exact pair, bot/stage,
live session and explicit confirmation in the correct order. Web-origin
ends on web; bot-origin ends on bot. Return NULL denied, 0 first
confirmation, positive binding revision after committed finalization.
No automatic replacement of occupied identities. A change to a different
Telegram identity must originate on the TOR website after revocation;
re-enrolling the same pair is not an identity change. Revoke invalidates
the shared binding, contacts, open challenges and unsent delivery intents;
retain handoff/unknown evidence. A new binding receives a new ID.

Provisional 10-minute TTL and 30-second issue cooldown. Before exposing
routes: generate high-entropy secret using existing TOR crypto, digest
only, no query logging/referrers, bounded rate limits across actors,
CSRF/Origin, authenticated bot principal rechecked in transaction,
verified Telegram private-message envelope, safe pair preview, challenge
retention, concurrency tests and account/security audit integration.
Privileged accounts and Admin bot binding are deliberately denied until
fresh existing TOR step-up is integrated; revoke for privileged web
accounts needs that path too. No OIDC, F59 approval or F60 consent.

SQL tests on disposable PG fresh/upgrade/runtime exercise both directions,
session/scope mismatch, expired/replayed proof, occupied identity, explicit
second contact, revoke and queued delivery suppression. No production
migration, no secret or service provisioned.
