# DIRECT-DELIVERY-01 — direct-first reader

Status: guarded direct signer, hybrid reader, tariff separation, PACK guard and bounded HEAD reuse implemented; not production activation.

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

## DIRECT-05a — protect direct delivery before measuring PACK

The existing automatic FREE planner selects eligible catalog receipts, not
demand. A PACK can require a separate Range GET plus VPS processing at every
read; fewer stored objects are not proof of fewer GETs. Do not select a cold
threshold or assume absence of observations means inactivity.

Until actual workload and storage/provider measurements are reviewed,
the explicit direct-first runtime rejects simultaneous automatic PACK planner,
automatic activation/cutover, or PACK-only new imports. The Rust startup
and VPS release guard enforce the same rule. Existing PACK readers and
the separately approved inactive candidate builder remain available;
legacy profiles with direct-first off are unchanged. No object is unpacked,
moved, deleted, published or silently marked cold. An operator must explicitly
resolve an incompatible profile; this is not a permanent ban on PACK.

The inventory SQL now groups current versus noncurrent logical placements
and recent confirmed first starts (30-day exploratory window, not a threshold).
It excludes user identities. The start signal is incomplete: no repeat or
anonymous read counts. Missing observations are labeled unknown. Do not
derive a cutover policy or deletion eligibility from these counts.

## DIRECT-06a — bounded presign metadata reuse

Only the opt-in direct-first reader uses the cache. FREE reader and the
separate guarded encrypted chapter signer each have a fixed provider/bucket
namespace, maximum 4096 entries (64 shards of 64), and 60-second
non-sliding positive evidence. Key = canonical object path, digest and size.
Concurrent probes for one key share its async lock; other keys are independent.
A full shard evicts idle entries, never in-flight ones; saturation fails closed.
Failed probes deny for two seconds to limit same-key outage retries. The
10-second bound covers the SDK call including retries. No new dependency,
network service, disk cache, user identifiers, plaintext, keys or URLs.

This deliberately relaxes fresh provider metadata evidence at grant issuance
for at most 60 seconds, not authorization or byte verification. The S3 GET
can fail after any signed grant. Browser SHA256/size/AEAD checks remain
mandatory, placement and C/D rights are checked every grant, and signed URL
TTL does not grow. Requires immutable private objects and correct deletion/
retirement policy. A provider mutation or outage during the warm window can
produce an unusable grant; after expiry no stale success is served. Never
cache HEAD evidence for publication, audit, GC, internal sources or assets.

Cache counters report logical probes, hits, failures and saturation; not
provider-billed attempts or total GET counts. Real MinIO fixtures assert
100 repeated signings of one valid object need one HEAD, and mismatched
immutable identity is denied. Unit tests cover concurrent same-key probes,
non-sliding expiry, failure cooldown, timeout and memory bounds. Production
interval export and distinct-key admission/rate limits remain DIRECT-06b.
No persistent storage or runtime setting is changed.

## DIRECT-06b — operation counters and bounded cold admission

The existing authenticated local `/metrics` endpoint exports cumulative
logical SDK invocations (HEAD, GET, Range GET, PUT, LIST, DELETE) by four
fixed chapter-adapter scopes. Presigning itself is not a remote operation.
Verified server read bytes and successful HTTP grant/source construction
counters are separate. No per-reader, per-object or URL labels. The
counters include internal adapter use, not just public reading; source
responses are built responses (including possible HEAD handling), not
proof of a completed download. Browser GETs, SDK retry attempts, other
storage services and provider-billed traffic are not captured by these
counters. Reconcile intervals against provider operation and billing data.
Existing security metrics collector is unchanged; scrape the protected
endpoint independently and treat a process restart as a counter reset.

A direct reader's cold metadata cache now permits at most 16 simultaneous
logical HEADs, 32 new HEADs/s sustained and 64 burst per cache instance.
Warm entries do not spend this budget. Admission fails closed without
an extra provider call; canceled calls still spend the token, but release
the concurrent slot. This is an initial technical guard, not a global
monthly spending cap. The existing per-actor PAID and request concurrency
limits remain. In direct-first FREE mode, reject HEAD and speculative or
cross-site grant requests before resolving the edition. Browser signed
URLs can be replayed until expiry, so backend counts cannot cap their
actual provider GETs; keep TTL, provider policy and spend alerts independent.

Unit tests exercise burst/refill, warm reads with exhausted tokens,
concurrent rejection and fixed metrics cardinality. Retain the prior
real-provider and authorization witnesses. No change to production flags,
SDK retry defaults, publication verification, or signed capability TTL.

## Next slices

- DIRECT-05b: after collecting real read/transport/provider counts, measure
  storage savings against range GET, CPU, bandwidth, candidate verification,
  retention and rollback costs. Review a conservative cold-edition policy
  and a final live-demand recheck at activation; no automatic historical
  PACK promotion until evidence supports it.
- DIRECT-06/07: equal-workload HTTP/browser and PG/S3 measurements, test
  cold and hot reads, revocation and concurrent switches; exact-SHA CI,
  provider acceptance and operator rollout. Never claim placement counts
  establish a measured performance gain.

Related: tor-store-drop-u-selected-reader-startup.md,
tor-store-drop-u-selected-source.md, tor-store-drop-u-tariff-transition.md.
