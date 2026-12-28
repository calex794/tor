# CI: isolate the exact ENOT lease progression fixture

Two independent runs on December 12 reproduced the same foundation
failure at book_delayed_schedule_pg.rs:383: R3 candidate 49024883185
expected 1075, claimed 1224; mixed baseline without R3 49026928141
expected 1073, claimed 1222. The test claims from a global shared queue
and later jumps to current wall time plus ten minutes. Prior tests can
leave other due slots. The claim implementation intentionally orders
the global eligible set and uses FOR UPDATE OF s SKIP LOCKED.

Only the test changes. Hold all preexisting unfinished non-invalidated
slots in a separate transaction before creating its two fixture books;
the actual global claim path skips locked rows. Preserve every original
assertion about due boundary, concurrent claim, lease expiry, epoch,
budget, invalidation, and wall-clock authorization. Roll back the
separate transaction after the original fixture-only cleanup.
No deletes or updates to earlier slots, no query/timeout/runtime change,
no weakened book-ID assertion or altered clock. A regression in SKIP
LOCKED would now also fail. Full foundation and repository CI required.
This is the supported explanation from source and repeated failures,
not a captured identification of the exact foreign fixture row.
