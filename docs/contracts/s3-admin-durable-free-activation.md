# S3-ADMIN-03b3b — durable FREE authorization (stopped runtime)

After #1409, a reviewed generation can be prepared exactly. A later save or
stopped selection must not implicitly change the last durably authorized
generation. This slice is separate from the local prepared slot (#1415).

## Independent operator evidence

The additive migration adds a migration-owner attestation table, with a
foreign key to the exact reviewed revision, bucket and immutable nonce.
The two SHA-256 values identify independently reviewed provider-policy and
DR reports. Hashes alone are not verification. The application cannot
admit attestations: revoke its writes, reject non-owner inserts even after
a broad grant, and make all records immutable. The attestation is stamped
by PostgreSQL, valid for recording for 15 minutes, and may be used once.
No external evidence has been produced by this change. The future operator
admission procedure must verify the actual reports, their scope, provider
permissions, release and recovery requirements before inserting a record;
there is deliberately no HTTP or app admission API.

## Durable compare-and-swap

The A-owned scope storage.s3.free.activate.v1 binds a new one-use password
proof to the expected activation revision, exact reviewed generation,
independent FREE bucket, approval ID and both evidence hashes. G consumes
the proof under the existing account/role → session → profile lock order.
The latest activation receipt and latest review must match the intent.
Authenticated V2 credentials must exist; the approval must match and still
be unexpired. Append exactly one new authorization receipt in the same PG
transaction. The new activation revision is monotone, independent of review
revision. Rotating or rolling back to a previously used generation needs a
new review, approval and proof. Replaying a committed proof or stale CAS
cannot create a second receipt.

Empty history means activation revision 1 and no authorization. Recovery
selects the latest authorization **before** filtering the expected complete
identity. A newer stopped review is not an authorization. The receipt
survives approval expiry; expiry limits the recording operation, not
retention of an already committed receipt. Recovering a candidate is not
permission to expose the SDK client. Before wiring a live process, require
post-commit reconciliation (including lost ACK and process restart),
independent provider/DR revalidation and bounded old credential lifetime.
No arbitrary old generation fallback.

## Verification and scope

The existing isolated S349 PG18 fixture uses only synthetic report digests,
the separate local migration-owner connection and real A-issued password
proofs. It tests missing/mismatched evidence, denial of application inserts
even after a temporary broad grant, exact proof binding, replay, review
independence, new repository recovery, stale identity, racing activation
writers and a new authorization for rollback. Require the exact
S3_ADMIN_DURABLE_FREE_AUTHORIZATION_PG_OK marker in paid-private-e2e logs
and all integration/rules checks. No external Yandex calls, operator
attestations in production, active client publication, route or flag changes.
PAID, cover/CDN and staging remain distinct. DATA-READY remains open.

## Explicit acceptance and prepared SDK recovery

Use the existing test-only psql pattern; tor-web does not link SQLx directly.
The migration-owner helper accepts only the exact disposable CI URLs and
never appears in production code. The required marker is checked by the
shared real PG/MinIO script; a missing marker with successful fake Cargo
must fail before the foundation receipt. The SDK recovery method now
prepares the same fixed-bucket FREE snapshot from the exact latest durable
authorization, retaining the review revision and immutable generation.
A newer stopped review cannot replace it. The fixture verifies recovery,
rotation, stale authorization refusal and rollback with retained old
snapshots. This is not a running slot or provider revalidation. A future
controller must recheck the full durable activation identity before local
publication and enforce a bounded freshness/failure policy.

## Negative controls before local publication

The isolated PG fixture creates an already expired synthetic attestation
using a transaction scoped to the exact disposable migration-owner DB;
the insert stamping trigger is re-enabled before commit. No production
admission path is weakened. A real A-issued activation proof with this
expired attestation must fail without consuming the proof or appending a
receipt. A real review-scoped proof with identical activation digest and
revision must also fail without consumption. The shared S349 fixture
checks these controls before emitting its existing mandatory durable
marker. The final INSERT rechecks both bounds of the approval lifetime,
not only expiry. Neither a failed validation nor an aborted transaction
may promote the selected credentials.

## Combined acceptance with the prepared local CAS

Integrate the independently accepted local slot from #1415 with durable
authorization in this branch. The existing PG/MinIO lane must execute all
eight named pg+s3 unit tests and both PG evidence markers. The shell mock
negative controls omit each result individually. Preserve the local slot's
strict revision/nonce CAS, old snapshot lifetime and poison failure.
No runtime publication is authorized by this combined change; controller
reconciliation and external evidence admission remain separate. Full
exact-head integration and Repository rules are required on the current
main base before any merge.

## S3-ADMIN-03b4a — stopped durable-to-local reconciliation

A private local slot and its full durable receipt are serialized by a
process-local async refresh mutex. The caller supplies the complete latest
receipt or explicitly expects an empty ledger. A duplicate successful
refresh reuses the same Arc. Preparation occurs outside the database fence.
Then a read-committed transaction takes a shared lock on the same singleton
row as activation writers, checks the exact committed receipt including
approval ID, and performs the short local CAS before releasing the fence.
Wrong bucket, old/nonmonotonic receipts, wrong approval, and disappeared
ledger are refused. No arbitrary reviewed snapshot enters this private slot.
The returned Arc is prepared only and is not a request or worker lease.
Errors return no snapshot. An interrupted read transaction after local CAS
may leave a prepared pair in memory; the next refresh must recheck the
receipt before returning it. No distributed atomicity or remote credential
revocation is claimed. No provider I/O or client construction under the
PG lock, no running route or worker wiring, and no new migration/dependency.
The existing real PG fixture checks empty startup, duplicate refresh, new
review independence, concurrent refreshes, old Arc retention, cold restart,
stale receipt, wrong bucket/approval and rollback. Require the exact
S3_ADMIN_STOPPED_FREE_RECONCILIATION_PG_OK marker in existing acceptance
and an isolated shell mock negative control. A fresh provider/DR gate,
process restart/failure fencing and bounded request/job lifetime remain
required before any live publication.

## S3-ADMIN-03b4b — bounded refresh and cancellation

Limit the entire stopped refresh (including refresh mutex and pool acquisition)
to eight seconds; independently set transaction-local PostgreSQL lock timeout
3s and statement timeout 5s. Timeout returns Unavailable, never a stale
prepared result. Server-side limits prevent an indefinitely blocked SQL
statement even when the caller drops the future. No production timeout or
pool defaults change. The disposable S349 fixture holds the singleton row
in another real PG session, observes the refresh blocked in pg_stat_activity,
drops that future, and verifies a subsequent attempt returns Unavailable
while the gate is still held. After releasing it, the existing concurrent
refresh test must succeed and retain one Arc; earlier retained snapshot
identity stays unchanged. These controls precede the mandatory existing
reconciliation PG marker. This tests cancellation before publication, not
process kill after publication, distributed freshness or remote revocation.

## S3-ADMIN-03b4c — stopped recovery in fresh OS processes

The existing isolated S349 integration fixture starts the same test binary
as a separate, explicitly selected test helper with fresh PG connections,
no inherited local slot, and only the disposable loopback database. The
child reads the latest durable receipt and reconciles an empty stopped slot,
then reports its non-secret full identity (no SDK credentials). The parent
requires the expected identity, observes that the child is alive, forcibly
terminates and reaps it. Repeat after a newer stopped review but unchanged
authorization, after a committed rotation, and after an authorized rollback.
Each child has a bounded readiness wait and watchdog; RAII kills it on
failure. The parent emits S3_ADMIN_STOPPED_FREE_PROCESS_RESTART_PG_OK only
after all three real subprocess checks. Shared CI explicitly requires that
marker and tests failure if missing. The helper is excluded from the normal
ignored parent run; without explicit child mode it performs no I/O.
This proves process-loss recovery of a previously committed authorization
and prepared local client; it does not simulate loss of a PG commit ACK,
kill mid-transaction, live traffic, credential revocation or external DR.
No production binary, migration or dependency changed.
