# FUZZ-14A — generated queue and finalizer sequences

Four fixed seeds in each existing owner contour. The G-owned
chapter_import_jobs_pg binary calls the actual queue API: lease/retry,
expiration/reclaim, stale epochs, owner privacy, and terminal
cancellation/failure. Verify job status, attempts, epochs, source and
trace identity and zero chapter writes. Existing S023 controls retain
command replay and conflict checks.

The B-owned chapter_import_job_finalize_pg binary calls the actual
transactional chapter finalizer on scoped, synthetic running-job rows.
Lease expiry/reclaim and cancellation here are SQL fixtures, not
evidence of queue implementation. Verify old chapter and version IDs,
bodies, visibility, publication/draft pointers and exact batch facts,
including rejected payload and overlap. Two batches per seed;
successful draft, release, and public append/cancel/overlap outcomes.

Both use the exact disposable CI URL guard and bounded 60s execution.
The original HTTP worker test remains unchanged and is the cross-domain
integration contour. Both PG test binaries are already mandatory
selectors. No new dependency, workflow, production source, or engine.

## Architecture correction

Initial web placement failed to compile because tor-web has no SQLx
dependency. The attempted books test dev-dependency on imports was
rejected by feature-first rules (run 49538535134). Remove that edge and
restore root Cargo.lock and crates/books/Cargo.toml byte-for-byte.
Do not weaken the architecture check. Real queue and real finalizer
now execute in their respective owners; do not describe the separate
SQL fixture model as a complete combined API state machine.

Fresh CI must show both FUZZ-14A_QUEUE_OK and FUZZ-14A_FINALIZER_OK,
as well as historical FUZZ-11B_OK for the four finance sequences.
No execution claim until confirmed.
