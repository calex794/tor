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

## COVERAGE A2 — separate visible text from segment coverage

A1 head e1efd444 completed the 1M-book, 1,024-reader/2,048-tab,
30-minute load (job 155461920302): 124,081 acknowledgements, zero
retries/mismatches, P95 write 7.04 ms, peak process RSS 61,536 KiB.
The additional distinct-edition authority query averaged 0.20 ms.
The load still uses plaintext fixtures, not a full encrypted-route soak.
Integration and REC preflight reported one Rustfmt difference.
The browser job 155461919975 failed the common UTC slot assertion after
introducing the private reader. It did not record per-route grant or
geometry evidence. FLOW-SCALE short job 155461745053 also failed its
unchanged 180-page gate: 178 signed, two registration deadlines at
commit, five HTTP 503; all 180 persisted. Do not waive these gates.

A private reader can display complete short paragraphs while its save
forms and spacing prevent 60% of a virtual chapter segment from being
visible together. This is a measurement blind spot, regardless of
whether it fully explains the failed browser job. Keep the 60% segment
threshold and dwell, but separate foreground evidence from the segment
mask for fragmented private text. At least 60% of one actual visible
text piece (or viewport-sized part of a long piece), including horizontal
clipping, is required; hidden pieces, form-only viewport and timer gaps
do not qualify. A full valid 30-second slot can carry zero segments.
Do not infer coverage or completion from foreground time. The ordinary
reader retains its existing geometry rule. Bound the calculation as before.
Add deterministic dense-form/hidden tests, fix the VM DOM stub for the
existing contains guard, use a real interior text position in the
two-route browser oracle and log numeric per-route grant/mask/geometry
evidence. Retain the common full UTC slot, nonzero progress on both real
routes, shared session and lost-ACK assertions. No timeout or load gate
relaxation. Exact-head tests pending.

## COVERAGE A3 — authenticated BASIC login-preview

A2 b60aa2b4 passed the real public/private two-tab shared-session and
lost-ACK test (155501626788), and the unchanged plaintext representative
30-minute load (155501626376): 124,081 acknowledgements, P95 8.27 ms,
61,032 KiB peak RSS, zero mismatches/retries. The real PostgreSQL/MinIO/
Chromium direct encrypted reader emitted FLOW_V3_ENCRYPTED_LIVE_BROWSER_OK
in paid E2E job 155505403469 and its stored coverage assertion passed.
The raw fresh-schema test failed solely because tor_app had not yet
been created. Use the same conditional role grant as the earlier
issuer migration; PUBLIC execution remains revoked. Migration 212258
is still on this unmerged feature branch and has not been applied to
production. Do not modify the already accepted migrations.

The new scope is current authenticated BASIC full text, including
login-preview. Retain the exact version, book lifecycle, release,
session/account locks and encrypted storage checks. Use the existing
C auth_read_free_decision to distinguish full text from guest excerpts.
Permit the signed post-render offer after a verified same-origin
delivery. The renderer never switches a restricted source to an
S3 capability. The private and public full plaintext paths may also
offer V3 after verified open; issuer rejects unsupported age tiers,
and there is no guest, saved, paid or Layer authority expansion here.
Legacy plaintext storage placement remains outside the new bodyless
authority. No rollout-constraint or content-access change.

Extend the synthetic delivery oracle to restricted success and denied
confirmation, and exercise the real restricted encrypted source on
the existing one-book disposable policy fence with an independent login.
Assert no anonymous full reader/offer, strict same-origin CSP, zero
direct ciphertext requests, successful V3 acknowledgement and two
distinct persisted session identities for the two actual authorized
logins. Restore the fixture policy fence. New tests are pending.

The independent FLOW-SCALE short run 155501617464 persisted all 180
registrations but delivered only 179 signed markers (one commit-phase
deadline), with one retried transport 503. It is still a failed gate;
no changes to its limits, pool or workload.

## COVERAGE unified delivery

All supported full-reader routes now use one V3 collector: current FREE plaintext and verified encrypted SINGLE/PACK; login-preview full text after sign-in; saved/pinned FREE (including historical plaintext and encrypted); direct purchased editions; Layer paid and Layer archived FREE; and anonymous full-text renders. Admin/private preview and guest excerpts are not reading evidence. JavaScript-disabled browsers do not submit evidence.

The signed offer and each grant bind the exact edition and source. Authenticated sources share the existing ephemeral session link and time union; anonymous pages get a separate in-memory render token with no persistent cookie, fingerprint or cross-page linkage. Guest results are reported separately, and do not count as unique people. Exact current entitlement is rechecked for new masks and renewal, including pins, purchase revocation, Layer expiry and edition replacement. Failed delivery cannot start a reading session. The underlying content authorization, encryption, collector format and retention stay unchanged.

This change also repairs the unmerged 212258 migration's malformed dollar delimiters. Delivery-oracle cases cover all 13 paths, with real PostgreSQL/Chromium checks for anonymous, restricted and saved paths. Full CI and production activation remain pending; no previous failed gate is waived.
