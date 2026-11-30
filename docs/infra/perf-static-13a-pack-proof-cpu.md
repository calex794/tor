# PERF-STATIC-13a — isolate full PACK readback verification from Tokio

## Previous resource findings

PERF-STATIC-12a run 46477227227 / artifact 15405477408 reports eight
lexical pairs, seven of them one binding in
storage/admin_s3_profiles/selection/activation/reconcile.rs. The async
receipt mutex intentionally serializes stopped-only reconciliation across
bounded awaits and exact durable-ledger revalidation. The synchronous
slot CAS is short, SDK preparation precedes the PG fence, and there is no
network I/O under the fence. Its 8-second total, 3-second lock and
5-second statement deadlines remain intact. Do not remove the mutex.
The remaining pair is owner_transfer_tier's test; the first transaction
commits before the next checkout. No production fix is warranted there.

## Confirmed execution context

- Author CPU executor: 2 active, 8 in flight; permits remain in closure.
- Password hashing: non-queuing per-instance semaphore, closure-owned.
- PACK planner/worker compression: separate one-slot blocking offloads.
- Cover worker: blocking decode/resize; background loop stops on timeout.
- Chapter import: blocking UTF-8/parser/fingerprint; per-worker attempts
  are sequential; audit cancellation and combined budgets separately.
- Full independent S3 PACK proof: previously verify_full_pack ran directly
  on the async executor after two full bounded GETs. It hashes up to 16 MiB
  PACK and 1 MiB sidecar, parses manifest and decompresses/checks every
  frame (total decoded bytes <=128 MiB, <=4096 members).

## Change

Only full independent offline proof is moved to spawn_blocking. One
process-wide budget is shared by all proof adapters: one active full GET
and proof, plus one waiting caller (at most 30 seconds, without fetching
objects). Further calls return retryable Unavailable immediately. The
first CI run exposed a real regression: DROP-05a expects two concurrent
activation attempts to resolve as Activated and AlreadyActive, not fail
on admission. A bounded waiting place preserves that existing scenario
without concurrent full-object buffers or unbounded waiters. No new
production flag or dependency. Existing caller timeouts and lease fences
remain. Before cloning authority, enforce the verifier's count and decoded
budget (Corrupt on invalid authority). Transfer both permits and owned
immutable GET bytes/authority to the closure. A canceled waiter cannot
free the slot until the worker really exits; the worker has no network,
PG or publication side effects. Keep verify_full_pack, every independent
GET, full hashes, seek table and frame checks unchanged. Normal reader
single-frame decode is not modified; measure before adding per-read
blocking handoff.

Unit tests exercise shared admission identity, bounded waiting, queue
cancellation and timeout, actual worker-thread
isolation, single-thread timer liveness, cancellation with permit
retention, exact full proof receipt, corrupt readback and release on
failure. Existing real PG/MinIO proof, worker, activation, rollback and
reader tests continue to exercise the actual adapter. No timing gain or
global CPU bound claimed yet; compression, password and other executors
retain their existing limits. Next: quantify scheduler lag and shared
CPU pressure on release builds before adjusting those limits.
