# S060 — IndexNow: восстановление после неопределённой отправки

A process may die between a provider response and its PostgreSQL commit.
An unknown Retry-After cannot be reconstructed. The durable dispatch fence
blocks subsequent leases even after expiry; an actual response commits the
full cooldown before clearing that fence and before settling URL rows.
An indefinite provider deadline also stays fail-closed.

## Upgrade and rollback boundary

Deploy the additive migration and the new dispatcher together with all old
senders stopped. Do not mix old and new sender binaries: old binaries do not
honor the new fence. A rollback must keep external IndexNow sending disabled
until the active fence and provider deadline have been reviewed. Do not
drop the new state or edit old migrations.

## Explicit operator procedure (not an HTTP action)

1. Disable external IndexNow sending in the persistent deployment
   configuration (`TOR_INDEXNOW_SEND_ENABLED=0`). Stop every process that
   could submit IndexNow requests and confirm no old sender is active.
   Do not infer this from a single web instance's environment.
2. Confirm provider restrictions have ended. If the response was lost,
   the deadline is unknown; do not recover until clearance is independently
   established. Record the maintenance ticket/reference. No live request
   is used as a probe.
3. On the intended TOR database, with a privileged database operator
   connection, inspect the singleton's lease_epoch, lease_until,
   dispatch_pending, next_attempt_at, manual_pause_until, and last outcome.
   If a lease is still live, stop. Do not force its expiration.
4. Execute the reviewed recovery function with that exact observed epoch,
   explicit confirmation, and a short ticket identifier (not a key or URL):

   ```sql
   SELECT public.seo_indexnow_recover_sender(
       <observed_epoch>, 'egress-disabled-provider-cleared', 'OPS-123'
   );
   ```

   Replace the placeholder; do not reuse an old epoch. False means no
   change (stale epoch, live lease, or no indefinite/uncertain hold).
   The function is security-invoker, revokes public execute and additionally
   requires both the current and session database users to be superusers.
   It increments the sender epoch, preserves finite deadlines and separately
   recorded manual pauses, imposes at least one further hour of quiet time,
   retains the 429 streak, records the latest recovery timestamp/reference,
   and logs the recovery. It does not settle or delete any URL.
5. Verify the singleton and diagnostics. Keep egress disabled until a
   separately authorized startup; neither recovery nor a site restart
   automatically enables it.

The confirmation is an operator attestation, not a database proof of the
actual process environment or provider clearance. Never grant recovery to
the web application or add an automatic reset of this fence.
