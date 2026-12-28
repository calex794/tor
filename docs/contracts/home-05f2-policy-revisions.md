# HOME-05F2 — immutable home policy revisions

## Persistence contract

A single append-only PostgreSQL table stores validated policy snapshots,
their actor, predecessor, creation timestamp, optional restore source and
hashed command key. Migration 202999212010 starts revision 1 with the
existing 40/10/80/30/30 policy. There is no paid field or financial write.

- The primary key is a monotonic revision; the predecessor FK requires the
  immediate prior revision. No separate mutable current pointer exists.
- The highest committed revision is current. The expected revision is
  supplied with every command. Simultaneous writes of the same successor
  cannot both commit. A stale non-replay command conflicts.
- Identical administrator/key/command retries return the original snapshot,
  including after subsequent changes. Reusing the key for a different
  command conflicts. Only a SHA-256 key digest is stored.
- Restore copies the policy of an older revision into a new revision.
  Database constraints and a trigger verify the copied values.
- The existing PostgreSQL editorial_administrator() function locks and
  checks the active account, valid session and current administrator role
  within the write transaction. The new insert trigger checks the same
  actor even when a caller bypasses the repository. Revoked authority
  denies even an identical retry. Rows cannot be edited or removed by DML.
- SQL constraints duplicate the typed Rust bounds. Current reads validate
  persisted values; invalid or missing state fails rather than silently
  substituting a less restrictive configuration.

## Acceptance

The real PostgreSQL integration test uses two concurrent administrators'
commands from one authorized actor with the same expected revision and
different keys, then checks the exact winner, stale/key conflicts, replay,
nonadministrator rejection, restore, immutable DML rejection and role
revocation. The test restores the initial policy via a new revision;
history intentionally survives until disposal of the test DB.

This slice is not yet a live setting switch. Public selection still uses
HomePolicy::default(). No UI, new reader tracking, paid promotion, flag
change or VPS migration/deployment. F3 adds the protected administrative
screen and history; F4 binds one validated policy revision per request.
The exact migration, grants and Rust/PG tests require CI verification.
