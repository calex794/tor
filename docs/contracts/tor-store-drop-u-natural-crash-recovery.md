# DROP-U: real SIGKILL and natural lease recovery (test only)

On the existing attested disposable PostgreSQL/MinIO paid E2E lane, publish
two actual encrypted SINGLE chapters and prepare a bound occurrence.
Hold the second chapter while the first real managed tor-web process
opens the first. Observe its genuine claim epoch, exact lease expiration,
one receipt, one remaining cap, and correct anonymous HTTP content.
Kill that child with SIGKILL (Linux); wait for its unsuccessful exit.
Release the controlled chapter hold and start a replacement process.

Do not modify the real process's lease. Observe unchanged partial progress,
epoch and lease repeatedly while the database clock is before expiry.
The replacement may serve the already FREE edition but cannot open the
second before lease expiry. After natural expiration it must complete
exactly once, with both original editions, two receipts, zero remaining
cap, a closed slot and one additional claim epoch. Report recovery wall
time and repeated pre-expiry checks. Require the exact standalone
DROP_U_TARIFF_NATURAL_CRASH_RECOVERY_PROOF_OK marker and missing-marker
negative test. The initial synthetic fixture claim is expired only before
the first real process starts, as in the earlier controlled witness.

This adds roughly two minutes to the real paid E2E lane. No production
code, schema, dependencies, configuration or deployment. It tests abrupt
exit after a committed first chapter, not a crash at an arbitrarily
selected transaction instruction or the entire host losing power.
