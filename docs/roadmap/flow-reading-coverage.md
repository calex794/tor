# FLOW-SESSION coverage · F-12 / S046 · #1959

## Baseline and boundary

Inventory of the reader at b600ba0d, with the V3 baseline reviewed at
b4665dac (#1955). The delivery test runs independently on main. Integrate
the V3 changes in this same workstream only after #1955 lands and the
branch has been synchronized. No release, new service, switch, client
identity store or change to a reader's authorization follows from this map.

#1955 starts by default on a visible authenticated, unrestricted public
BASIC / FREE plaintext render with successful exact open capture. Its
ReadingPage, flow_exposure/client.rs, flow_reading.js and
flow_reading_issue currently assume that narrow path. A login that can
load HTML, a bodyless shell or a downloaded object alone cannot establish
a rendered edition. Missing telemetry is unknown.

## Route and authority inventory

| Entry | Authoritative decision and edition | Earliest possible client evidence |
| --- | --- | --- |
| GET /reader/{id} | public_reader_http.rs uses public_chapter_with_transport_for_session. For a live login, PgFreeOpenCapture.record_for_session confirms the exact FREE version. The restricted excerpt, paywall and degraded response exit separately. | Full server-rendered, nonempty chapter spans in the visible article. Exclude excerpts even when they contain real text. |
| GET /read/{id} | auth/private_reader.rs requires the login and uses that digest in the FREE query. Current visibility and restricted-transport policy apply. | Distinguish the private plaintext article from its S3 shell. Never infer access from saved place, completion, login redirect or the open counter. |
| GET /me/library/saved/{id} | auth/saved_free_chapters.rs calls pinned_free_chapter with the current actor, chapter and session. saved_transport selects the pinned version, including privately eligible ordinary deletion. | Use the saved body or the verified delivery below. Keep the existing script-free CSP on ordinary saved plaintext. Those pages are outside JS coverage. Archive progress remains a distinct operation. |
| GET /read/paid/{chapter_id} | paid_grants_http.rs uses PgDirectEntitlements and the owned purchase. chapter_grants.rs independently checks session, origin, CSRF, purchase, immutable version and delivery. A later publication cannot replace this pin. | newboo-paid-reader.mjs after decryptPaidGrant or readSelectedPaidText, purchase-specific progress lookup and successful reader setup. A late capability refusal clears text even after renderPaidBlocks. Clear on pagehide and reauthorize on restore. |
| GET /read/layer/{chapter_id} | paid_grants_http/layer_reader.rs checks toc_anchor_with_revision. D resolves the Layer CURRENT edition again on delivery. A purchase id is invalid with this source. | Both branches in newboo-layer-reader.mjs must finish rendering. Use the actual authorized version. Keep Layer independent of purchased progress and completion. |
| GET /read/layer/free/{id} | free_reader_http/layer_archive.rs checks active session and archived_free_version. The actor's historical entitlement and frozen version govern the private source. | newboo-layer-free-reader.mjs after verified bytes, length, SHA-256, strict UTF-8 and text insertion. Exclude status messages and images. |

The following paths are transport choices beneath the reader routes.

- newboo-free-s3-reader.js handles FREE SINGLE, restricted same-origin,
  PACK and encrypted SINGLE. GET /api/v1/chapters/{id}/free-source-plan
  selects transport only. Resolve /free-grant, /free-pack-source or
  /free-cipher-grant under that same chapter path. Compare the selected
  version, authenticated content, bounded size and digest before render.
  A saved request must retain mode=saved and its version. No fallback
  from denied protected delivery to a public source.
- For an authenticated current FREE delivery require the matching
  POST /api/v1/chapters/{id}/free-open acknowledgement before measurement.
  A lost or denied reply can leave readable text with unknown evidence.
  Guests and saved/archive readers cannot obtain a pin by this route.
- POST /api/v1/reader/chapters/{chapter_id}/delivery-grants separates
  an owned purchase from source=layer. Both browser AES-GCM and the
  negotiated same-origin verified source must reach the text renderer.
  A server-signed short-lived delivery response must bind the exact edition
  and authority source. Never accept a client-selected version as proof.
- POST /api/v1/reader/layer/free/{id}/grant can deliver a verified source
  or a signed SINGLE. The existing 404 legacy /pack path independently
  reauthorizes. A 403 must never trigger that fallback.
- Exclude HEAD, speculative loads, login redirects, unavailable identity,
  TOC, snippets, media, author/moderation/admin previews, error text and
  progress forms. The account route /me/behavior is retired.

## Measurement contract for integration

Use only POST /api/v1/flow/observations and the existing FLOW control.
Start automatically when a signed delivery and a successful, visible,
nonempty text render coincide. Keep the reader usable if FLOW is off,
slow, expired or unavailable. Use no confirmation dialog. Check both
event orders, including cached delivery before the observer loads.
Do not start from generic DOM mutations. A renderer readiness signal is a
client assertion and cannot grant authority. Stop sampling immediately
on teardown, replaced content or hidden document. Never backfill the wait
for delivery, hidden time, suspension or an incomplete interval.

For an account, require a live login and its CSRF pair. Bind the issuer
to a specific source and immutable version. Recheck that source at issue
and renewal, and reject new writes after revocation, including during
a previously valid grant. Keep committed receipts idempotent. Validate
the entire batch before mutation. Loss of an ACL or login cannot be
converted into a guest request. Continue unioning time for overlapping
tabs within the same live login and epoch, with progress per immutable
edition. Keep the existing idle, hard, capacity and cleanup bounds.

Guest scope is one successful public unrestricted full render. Use an
independent server-random in-memory proof for each response, separate
signing domain and binding, private no-store, same-origin POST and the
existing custom observation header. Keep the 120-second start horizon
and cap guest measurement at one 900-second grant without renewal. Bind
all retries to the original render. On login or invalid session stop and
discard unsent guest data. Never share a scope across refreshes, tabs or
logins. Enforce bounded admission before allocating state. No persistent
identifier, fingerprint, IP or User-Agent key, cookie, storage or account
join. Show guest renders separately from authenticated sessions. They
cannot estimate unique people. Keep disclosure and the global stop in
force. Do not enable identity linkage.

Wire data must exclude text, keys, signed storage URLs, object digests,
purchase ids and personal data. Suppress reader URL referrers on private
telemetry. Keep access, purchase, billing, pinning and canonical reading
events independent. Segment evidence is partial. Unobserved activity
cannot be classified as abandonment, completion or a negative signal.

## Verification

Run the following command with the repository's Playwright and Chromium.

```sh
node tests/load/flow_reading_session/delivery.cjs
```

This isolated regression uses synthetic HTTP with the real reader
JavaScript, a new context per case and fresh, disposable WebCrypto data.
The test holds the delivery response to examine the empty shell, then
checks text, open confirmation, route provenance and failure cleanup.
A GCM tag fault retains a matching ciphertext SHA-256. JavaScript-disabled
contexts must never fetch a body. The current FREE encrypted delivery cases supply a synthetic offer only on
successful open confirmation and check the real V3 browser start request.
They deliberately refuse that start; they prove delivery ordering, not
production permission or successful collection.

The first incremental implementation also admits the account-only /read/{id}
plaintext render after its exact open succeeds. The existing V3 issuer still
enforces the same public unrestricted BASIC/FREE edition policy; no additional
publication authority is granted. Private geometry excludes interleaved save
forms and measures only text rectangles, with a 2,048-piece sampling bound.
The live two-tab test now combines public and private routes, including
disabled JavaScript and absence of a private telemetry referrer.

Integrated acceptance still requires disposable PostgreSQL and Chromium
with real publication, login, owner, saved revision, refund, Layer expiry,
guest, disabled-JS, visibility, refresh, multitab and dropped-ACK cases.
Check exact server masks and no mutation on refusal. Repeat the 1M-book,
1,024-reader, 2,048-tab, 30-minute measurement with representative paths
and resource counters. Preserve the existing deadlines, pool and thresholds.
Record the actual tested commit, failures and measured coverage separately.

## COVERAGE A1 — current authenticated unrestricted encrypted FREE

Accepted foundation: #1955 merged at 38c93658, 10/10 workflows, 25/25
integration jobs, full representative soak job 155391657498. The
preparatory browser delivery test passed on c1e8b6f2; integration job
155440283243 failed three existing editorial HOME tests, not the delivery
oracle. New exact-head CI is required.

This increment reuses the successful C FREE open confirmation POST.
Only its successful 204 response carries a server response extension;
the existing FLOW middleware signs the exact immutable edition and
current login if its gate and key are active. A renderer consumes that
opaque header only after verified, nonempty current encrypted FREE text
and successful acknowledgement, excluding restricted/saved/archive/guest
paths. Selected verified same-origin delivery and browser-decrypted
SINGLE use the same path. No offer on the empty HTML shell, no new
request to acquire a capability for text, no consent prompt or new
persistent client identity. A successful acknowledgement is client
render evidence, not proof of actual human attention.

New additive migration 202999212258 extracts the existing locked exact
current BASIC/FREE publication and login predicate. Plaintext retains
its original eligibility; encrypted bodyless editions additionally need
the attached, verified storage object, matching release and manifest,
and no ambiguous legacy storage representation. The old applied
migration is unchanged. The predicate is used in issue/renew and before
new packet projection (one bounded check per distinct claimed edition).
An exact committed retry under the same live authenticated scope remains
idempotent. Scope is still current unrestricted FREE; it never includes
saved, paid, Layer, restricted or guest permissions. New evidence after
hide/retirement/edition replacement is refused, even inside a previously
issued grant. Test-only owner-seeded storage fixtures with no issuance
slot remain independent of live issuance; tor_app cannot create them.
The 52-byte transport and existing session bounds are unchanged.

Extend the synthetic Chromium oracle to direct cipher and selected
same-origin delivery, including denial, bad hash/tag, no JS, wrong
version and denied open acknowledgement. Test the new predicate on
real PG/MinIO current and held/paid encrypted editions and reject
new masks after actual publication replacement in the existing issuer
test. These tests are submitted, not yet proven on the new head.
Integrated authenticated encrypted HTTP + live browser V3 collection,
remaining source-specific authorities, guest scope and representative
soak still need acceptance. No production activation.

The concurrent 86327655 private plaintext geometry/reader implementation is
preserved. This increment applies after synchronization with main d61abc73.
