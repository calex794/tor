# S3-ADMIN-02a — prepared credential snapshot, no activation

Depends on accepted #1190 / #1188. Stage 1 saved one inert profile. Stage 2
must support coherent dynamic activation without a restart, not changing
the environment of a running process.

## This slice
- New saves use envelope V2: the fixed provider/purpose and exact bucket are
  authenticated as AES-GCM AAD, with a random nonce. Existing V1 rows remain
  metadata only and require both keys to be re-entered.
- A backend-only loader accepts an independently selected expected bucket;
  validates envelope version, lengths, integrity and credential shape;
  returns zeroizing, non-serializable candidate credentials and a revision.
  No missing/invalid profile fallback, no HTTP endpoint, no runtime switch.
- Existing AUTH-06b live-administrator and exact-intent password proof
  consumption remain mandatory and atomic with each encrypted save. A fresh
  proof is required for rotation; replay and revoked authority fail closed.
- Isolated PostgreSQL + MinIO HTTP acceptance uses synthetic keys and an
  explicitly synthetic master key, issued proof, and a shared CI entrypoint.
  The repository fixture does not simulate a successful external HeadBucket.
  No request to Yandex, real objects or VPS.

## Remaining activation acceptance (separate changes)
1. Inventory current startup consumers: FREE SINGLE/reader, PACK
   reader/writer/planner/cutover, paid publisher/grants, covers and import
   staging. Preserve independent opt-ins, object locators and historical
   readers. Do not mutate AWS environment variables or route objects to a
   different bucket on a credential edit.
2. Create durable immutable candidate/active generations, distinct rollback
   snapshot, exact-revision CAS and live-admin authorization in transaction.
   Never treat a mutable singleton or HeadBucket as an activation proof.
3. Verify fixed target and provider policy, reader/CORS/Range and immutable
   write/denied delete behavior on disposable Yandex acceptance resources,
   including independent restore of PostgreSQL, objects and master key.
4. Use one coherent request/job-scoped runtime snapshot and preserve old
   in-flight grants. Test concurrent saves, activation, process failure,
   lost acknowledgement, rotation and rollback; fail closed on corruption.
5. Production release and live provider changes remain separately authorized.
   No active flag, deployment, live migration, physical deletion, or automatic
   activation belongs to this slice.

## S3-ADMIN-02b1 — immutable candidate custody

Each successful V2 save appends an exact encrypted generation in the same
transaction as the existing step-up consumption, singleton write and audit.
The random nonce is the immutable generation identity. The singleton remains
inert and is only the latest candidate locator, not an active runtime config.
The loader requires matching nonce, bucket, ciphertext, verification instant
and actor in both rows and authenticates the V2 envelope with the independent
expected bucket. An old binary writing a new singleton without a generation,
V1, a missing generation or mismatched metadata fails closed. The migration
backfills only the current structurally valid V2 candidate; it does not invent
historical saves. Update/delete/truncate of generations is rejected even if
broad application DML grants are reapplied. Synthetic PG tests require
concurrent saves from two sessions to retain both generations, preserve the
first receipt, reject proof replay and expose only one current candidate.

This is not activation or rollback. No runtime clients or endpoints are wired,
no historical key retrieval API and no active generation pointer. The next
slice must define a separate exact-generation CAS, active/previous pointer,
explicit administrator activation scope and provider evidence. Before live
activation, define bounded secret retention/revocation and independent restore
of the master key; encrypted old snapshots are not permission to keep old
provider credentials usable. No production migration or provider calls.

## S3-ADMIN-02b2 — stopped generation selection and rollback

The selected and previous generations are derived from the latest immutable
review receipt. An empty journal is revision 1. Each successful review
increments revision exactly once. A distinct password proof binds action,
expected revision, independent exact bucket and target nonce. Shared proof
consumption retains the existing role/account and session lock order; the
singleton row serializes saves and reviews. A new review can only select the
current authenticated V2 candidate; rollback can only select the preceding
reviewed generation. A different bucket, stale revision, arbitrary history,
replayed proof, revoked authority or failed envelope refuses without writing.
New credential saves never change the review journal. No runtime client reads
this selection, no HTTP route exists, and the original active=false check
remains. This is not a permission to activate or a provider evidence receipt.
Future activation must separately validate provider policy, independent DR,
key retention and coherent request/job snapshots. CI uses the existing real
password issuer and synthetic PG fixture for concurrent reviews and rollback.

## S3-ADMIN-03b1 — exact reviewed generation preparation (stopped)

Backend preparation takes an independently configured bucket, exact latest
review revision and exact selected nonce. The single PostgreSQL statement
selects the latest review **before** filtering the expected identity, joins
its immutable encrypted generation and authenticates the V2 envelope. Empty,
stale, wrong-target or cross-bucket requests fail closed; saving a new
candidate never changes the reviewed credentials. Rollback uses the newly
recorded review revision, not a historical revision. No arbitrary historical
credential lookup, singleton fallback, HTTP route, client switch or provider
request is introduced. Secrets remain in the existing non-serializable
zeroizing candidate type. A read observes one committed review snapshot; a
concurrent later review may supersede it. Future publication must recheck
exact identity with a separate authorized CAS and provider/DR evidence.
The existing isolated PostgreSQL fixture covers empty, exact, wrong target,
wrong bucket, candidate save independence, rotation, stale revision and
rollback. Require S3_ADMIN_REVIEWED_PREPARATION_OK alongside existing checks.

## S3-ADMIN-03b2a — prepared immutable FREE client snapshot

Prepare one explicitly pinned Yandex SDK client from the exact reviewed
FREE generation and an independently configured private FREE bucket. The
static credential provider, fixed HTTPS endpoint and region do not inherit
an environment credential chain. The snapshot contains the review revision,
generation nonce and bucket; it can be retained by Arc for an in-flight
request. A new prepared snapshot does not mutate an older one. The chapter
adapter is constructed only for the snapshot bucket, with no raw SDK client
getter. This is intentionally FREE SINGLE only: PACK adapters and separate
PAID, cover/CDN and staging profiles require their own wiring/acceptance.
Unit tests presign synthetic requests locally and verify both generations'
credential identity, region and endpoint without sending requests. No
provider approval, database migration, feature activation, HTTP endpoint,
worker wiring or live publication. Before runtime publication, recheck exact
review identity under the authorized durable activation CAS, enforce
provider/DR evidence and bounded credential revocation policy.

## S3-ADMIN-03b2b — bucket-bound FREE PACK capabilities

Extend the prepared FREE snapshot with separate Range reader, immutable PACK
writer and independent full proof adapters. All retain the exact same Arc
and fixed client generation. Existing PACK adapters accept trusted locators
with their own bucket; a snapshot wrapper must reject any mismatch before
calling them, even if the other bucket is otherwise valid. The wrappers
reuse existing validation, bounded Range, conditional PUT and full readback
without changing active call sites, exposing a raw SDK client, or giving the
reader a write/full GET capability. Offline tests prepare a structurally
valid foreign-bucket PACK and check all three refusals, shared Arc identity
and release after the final adapter drops. The matching-bucket guard is
also tested without sending requests. No provider probe or live activation.
Inventory, quarantine and other independent capability wiring are excluded.

## S3-ADMIN-03b acceptance — run both feature gates explicitly

The default storage crypto and S3-only provider unit suites do not enable
both pg and s3. Use the existing isolated paid/free PG18+MinIO CI entrypoint
to execute the four prepared snapshot unit tests with both features, and
require each named passing test in the captured output. The S349 real PG
fixture now also prepares exact FREE SDK snapshots before and after rotation
and rollback, verifies earlier snapshots retain identity, rejects stale or
wrong generations and emits S3_ADMIN_FREE_SNAPSHOT_PG_OK. The CI entrypoint
requires this exact marker. No external Yandex request is sent. Keep the
runtime activation/authorization, provider evidence and retirement stages
separate. Unit results alone do not prove actual provider readiness.

The shared shell-control-flow tests simulate the four named unit results and
the PG marker only inside their isolated fake Cargo process. They separately
omit each required result while returning success from Cargo and require the
real shell entrypoint to stop without a foundation receipt or leftover logs.
Pipe failures also remain fatal. Real PG/S3 acceptance is unchanged.

## S3-ADMIN-03b3a — stopped process-local prepared snapshot CAS

The fixed private FREE bucket slot starts empty. Acquisition clones a single
Arc under a read lock; replacement compares the full (review revision,
generation nonce) identity under one write lock. Reject a wrong bucket,
stale expected identity, duplicate or nonmonotonic revision. Rollback may
reuse the previous nonce only with a strictly newer review revision, so ABA
cannot revive a stale writer. Poisoned locks fail closed. No SDK construction,
await, provider I/O or retirement work under the lock. Existing requests
keep the Arc they acquired; dropping the final owner releases the old
snapshot, not necessarily every SDK clone or remote signed URL.
This local CAS is intentionally stopped: not wired into request handlers,
workers or durable activation. No runtime permission, PG activation receipt,
provider/DR approval or credential-revocation assertion. Later publication
must use a separately authorized durable CAS, crash/restart reconciliation
and request/job lifetime policy. The existing pg+s3 acceptance now requires
four additional named unit tests (eight total), and mock negative controls
omit each new marker individually. No dependencies or migrations.

## FND-02 alternative-write acceptance preparation

The existing isolated Yandex probe now also exercises CopyObject and
multipart completion via uploaded and copied parts against both synthetic
PACK and sidecar. Explicit authorization/precondition denials and unchanged
exact bytes are required; transport or malformed requests do not pass.
The alternative-write marker is not an approval to use the target FREE
credentials. External execution and separate policy, CORS, denied-delete
and DR evidence remain required. No runtime consumer, approval admission,
provider policy change or physical DELETE/GC introduced.
