# CORE-003 — durable delivery ledger (stage 1)

Source: Panda functional register CORE-003; TOR G-06/G-07 shared outbox
(`crates/ingest/src/repositories/outbox.rs`), MAIL reservation and uncertain
delivery (`migrations/202999100054_mail_dispatch_reservation_fence.sql`,
`202999100055_mail_deferred_queue.sql`). Reuse the fenced lease and
reservation patterns, not the internal projection's automatic retry.
Depends on TOR #2184/#2192 and Panda #4/#6.

One authoritative PostgreSQL ledger; no separate Panda database. Store only
event reference, purpose, recipient account reference, binding revision,
scope by bot, due/expiry, priority and delivery evidence. Unique business
key (bot, event, purpose, account) is independent of attempts and binding
revision; replay must not silently retarget. No text, destination address
or bot credential in this ledger. Retention of the source is independent;
a missing source cannot begin handoff.

Transitions: pending/deferred → leased → handoff → confirmed or terminal
outcome. Expired pre-handoff lease can be claimed with a new epoch.
Expired handoff → unknown; no automatic retry. Confirmed rate limiting
stores the whole retry_after and defers only while relevant; an excessive
delay cancels rather than shortening the provider wait. Duplicate exact
receipts are harmless. Late definitive evidence may settle a reaped
handoff; conflicting or already-recorded unknown evidence needs a separate
reconciliation workflow. No claim of exactly-once Telegram delivery.

SQL primitives are internal TOR operations, not a public interface.
mark_delivery_handoff returns only a ledger identifier; it does not
authorize a Telegram send. The future service must lock/recheck account,
binding, permission, consent, current source, rate budget and stream
credential before marking handoff and releasing a scoped permit.
No real producer, eligibility adapter, receipt HTTP routes, rate quotas,
quiet hours, digest, retention worker or live activation in this PR.
Blocked/moved are terminal for this intent; contact pause and protected
migration target reconciliation require F56/F60. Scheduling is earliest
due first with priority tie-break, provisional until fair per-chat
scheduling and critical reservation are implemented. The retry cap (12)
and 60/90-second lease intervals reuse TOR queue defaults/protocol.

Acceptance: PostgreSQL fixture runs on fresh, upgraded and restricted
runtime CI databases; duplicate staging, local outbox isolation, disabled
or foreign scope, expired lease, mismatched revision, one handoff,
429 timing, stale receipt, timeout/late receipt and extreme retry_after.
No migrations applied to production. Rollback: keep additive tables and
disable future producer/dispatcher; never delete unresolved evidence.
