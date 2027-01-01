# DIRECT-DELIVERY-01 — direct-first reader

Status: guarded direct signer, opt-in hybrid reader and tariff/transport separation implemented; not production activation.

Keep one configured bucket, immutable editions, live C/D rights, encryption
and the existing verified server source. Separate G physical placement
from transport. Never sign a whole PACK or reinterpret its old SINGLE as
active. This does not change policy for restricted, paid, Layer, admin or
saved reading.

## DIRECT-01 — baseline

`tools/direct_delivery_inventory.sql` is read-only, timeout-bounded, and
reports logical active placement separately from catalog/retained objects.
Run on the actual VPS during a low-load window. It does not measure S3
existence, traffic or access. Capture a common interval of request rates by
transport, S3 GET/HEAD and bytes, VPS RX/TX, CPU/RSS and PG counters; compare
equal workloads. Never log signed URLs, DEK, KEK or plaintext.

## DIRECT-02a — selected SINGLE guard

New explicit `PgSelectedSingleDelivery` reuses the existing signing port,
canonical AAD and exact G selection. It refuses PACK before signing and
rechecks generation after provider I/O (including ABA); a rejected grant
does not leave G. Existing C/D reauthorization remains mandatory.
Images retain their separate immutable object membership checks. The
legacy signer remains unchanged for existing callers. The guard is wired only by the explicit default-off hybrid reader mode; the
existing selected-only and legacy reader behavior remains available.

PG18/MinIO fixtures use the same exact FREE and PAID authorization paths:
grant on active SINGLE, deny PACK despite retained SINGLE, explicit
rollback permits a fresh grant, deny unrelated or revoked buyer. A provider
witness obtains a real signed GET, commits SINGLE -> PACK -> SINGLE before
returning it to the guard, and must produce HTTP 409 with no capability.
Existing same-origin, tariff, Layer, saved and admin compatibility tests
stay in place. The physical generation fence is an observed read snapshot,
not a transaction spanning HTTP response delivery; retain already issued
capabilities and retired sources for the full signed URL/read budget.

## DIRECT-02b/03 — hybrid reader

`TOR_DIRECT_SINGLE_READER_ENABLED=1` is an additional default-off rollout
selector, requiring `TOR_DROP_U_SELECTED_READER_ENABLED=1` and S3-only PAID
author mode. The strict release guard and the switch inventory accept the
same dependency. This does not start the tariff worker.

- Current encrypted FREE text-only, open/authenticated and selected SINGLE:
  existing browser cipher grant + WebCrypto. Restricted, illustrated FREE,
  saved FREE and selected PACK keep same-origin. The hybrid FREE direct
  endpoint explicitly rejects saved requests; existing live ACL gates
  reject restricted requests. Existing plaintext FREE remains unchanged.
- Direct purchased bodyless PAID: select the exact D-pinned version in G;
  SINGLE uses existing direct browser grant; PACK uses verified same-origin.
  Ordinary non-admin JSON chapter grants in hybrid mode must use the
  guarded G adapter even if requested by a stale shell. Layer HTML and
  administrator inspection retain their previous policy.
- No automatic fallback on denial, stale generation or provider error.
  A stale direct shell may receive 409 and must be opened again. Selected
  worker sources, guest-prefix and SEO consumers remain available.
- Actual PG/MinIO fixtures cover both HTML and grant transport decisions,
  active PACK denial despite retained SINGLE, unavailable PACK (no fallback)
  and restored SINGLE. Extend the existing Chromium witness to require
  a real external encrypted GET for direct purchased SINGLE and the same
  decoded edition. Existing selected-only browser behavior remains tested.
- This is not a request to enable the flag on production. Legacy paid
  non-bodyless editions need compatibility/placement inventory before
  rollout. Provider CORS, private policy, KEK backup and exact-head
  full CI are separate prerequisites.

## DIRECT-04 — scheduled tariff and transport independence

The startup prepares trusted selected-source workers separately from public
reader assembly. The tariff worker and both derivative workers use verified
selected bytes, not a browser URL or a DEK response. The selected-reader
capability remains mandatory so opened PACK, restricted and illustrated
editions always have a valid reader. The direct transport flag and tariff
worker flag can independently be enabled or disabled.

The existing actual-process PG18/MinIO fixture starts hybrid with the
tariff worker disabled, opens the first chapter in selected-only mode, then
restarts with hybrid transport while the same scheduled occurrence is
pending. The second opening must commit exactly once, with the original
two immutable versions and encrypted object identities. The same-origin
source still works; both opened SINGLE editions must also return their
original version and ciphertext digest and decrypt via a real signed GET
and WebCrypto. No new PUT, re-encryption or version is part of the tariff
transition. Existing read-only provider, CAS, PACK and derivative-worker
tests remain authoritative.

## Next slices


- DIRECT-05: decide hot/cold PACK policy only with measured costs; no
  repack/delete/backfill, no migration or runtime flag change in this slice.
- DIRECT-06/07: equal-workload HTTP/browser and PG/S3 measurements, test
  cold and hot reads, revocation and concurrent switches; exact-SHA CI,
  provider acceptance and operator rollout. Never claim placement counts
  establish a measured performance gain.

Related: tor-store-drop-u-selected-reader-startup.md,
tor-store-drop-u-selected-source.md, tor-store-drop-u-tariff-transition.md.
