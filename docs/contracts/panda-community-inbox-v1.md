# PROMO-CHANNEL-001/002 — first persistent registry and inbox consumer

Proposed I/G change on the F56 branch (#2195), incorporating the poll
allowlist correction (#2206) so anonymous poll aggregates are not redacted
before other consumers can process them. Previously redacted data cannot
be recovered. No modifications to other agents' refs.
Reuse the existing encrypted inbox, poll cursor, private principals,
F56 binding identity and G-06/G-07 atomic consumption pattern. No new
queue or storage service.

The registry has one durable ID per stage/chat, exact Promo bot and owner
binding, monotonic revision, pending/verified/suspended/disconnected
states, verification deadline and separate desired flags (all off).
These columns do not grant any operation. No enrollment/activation
endpoint or transfer/alias policy is installed. A verified row in the
test is a fixture; production still needs the two-sided challenge,
live role checks, binding/ACL fences, permission-specific proof and CAS.

PandaInbox exposes internal bounded pending ID pages (32 provisional)
and exact event consumption. The service decrypts the source row with
its stored scope and ID, classifies only already-redacted diagnostics
and exact bot membership events, and atomically finishes against the
same ciphertext under active principal/stream locks. A crash before
the commit leaves the event pending; after commit the row is gone and
the restriction remains. Concurrent/replayed finish cannot apply twice.
All membership changes invalidate previous verification; old events
cannot supersede a newer invalidation. Unknown chats are not enrolled;
desired settings are preserved, and other chat rows are untouched.
Unsupported messages, polls, callbacks and corrupt data remain pending.
Membership events are consumed as a restrictive registry signal only;
future Guard/Promo runtime must use the shared registry as its gate.
No global permission grant, automatic reactivation or Telegram effect.

No scheduler installed: a future bounded server loop scans by ID and
wraps, with explicit handlers and backpressure. Unsupported rows may
fill the existing inbox; this is intentional until other consumers are
available. No auto-delete of unhandled business events. Need integrated
retention, failure classification, audit policy and full live acceptance.
This PR does not expose a consumer route or change production flags.
