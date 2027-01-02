# S060 — IndexNow automatic recovery and exceptional operator hold

Before a provider POST, the existing HTTPS ownership proof is checked.
Failure before POST automatically retries after 1, 5, 15, 30, 60 minutes,
then hourly. No provider POST is made for a failed proof.

The dispatcher persists a one-shot dispatch fence before POST. A known
response commits the full provider cooldown before clearing the fence
and before settling URL rows. For a transient PostgreSQL failure, it
retries the same fenced write within the existing cycle deadline.

A lost outcome cannot reconstruct an unknown Retry-After. After the lease
expires, the next worker cycle atomically invalidates the old lease,
retains every queued URL and schedules one conservative probe after
1, 6, 24 hours, then daily, measured from the expired lease so downtime
counts toward the quiet period. Known finite restrictions and manual pauses
are never shortened. HTTP 200 resets the accumulated unknown streak.
Both streaks, deadlines and failure age survive process/DB restarts.
The UI exposes the persistent retry state; no per-error notification
or additional daemon is created. This is a conservative availability
tradeoff, not proof of compliance with a lost provider header.

## Upgrade and rollback boundary

Deploy the additive migration and the new dispatcher together with all old
senders stopped. Do not mix old and new sender binaries: old binaries do not
honor the new fence. A rollback must keep external IndexNow sending disabled
until the active fence and provider deadline have been reviewed. Do not
drop the new state or edit old migrations.

## Exceptional recovery (only a known indefinite restriction)

1. Disable external IndexNow sending in the persistent deployment
   configuration (`TOR_INDEXNOW_SEND_ENABLED=0`). Stop every process that
   could submit IndexNow requests and confirm no old sender is active.
2. Independently confirm the provider restriction has ended. Record the
   maintenance ticket/reference. No live request is used as a probe.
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

   False means no change (stale epoch, live lease, or no indefinite hold).
   The function is security-invoker, revokes public execute and additionally
   requires both the current and session database users to be superusers.
   It increments the sender epoch, preserves separately recorded manual
   pauses, imposes at least one further hour of quiet time, retains the
   429 streak, records the latest recovery timestamp/reference, and logs
   the recovery. It does not settle or delete any URL.
5. Verify the singleton and diagnostics. Keep egress disabled until a
   separately authorized startup; neither recovery nor a restart enables it.

The confirmation is an operator attestation, not a database proof of the
actual process environment or provider clearance. Never grant recovery to
the web application. Normal uncertain requests recover without this step.
