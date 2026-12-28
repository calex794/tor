# AUTH-PROFILE-06a — read-only historical notification inventory

A-06/E-08, S004/S015. Follow-up to accepted #1365. Current delivery and read-time
projection hide known legacy actor mailbox labels; persisted snapshots can still
contain those labels. Do not equate read-time privacy with physical erasure.

The repository exposes only aggregate counts for an explicitly bounded primary-key
interval. Capture a high watermark, scan at most 1,000 existing rows per batch,
advance to the returned last scanned ID, and stop at an empty batch or upper bound.
Markers match the existing read-path checks: @ in title/body/URL or %40 in URL.
These are indicators, not proof of private mailbox data. The matched subset has
one of the eight canonical actor event types, expected notification category, and
matching actor/recipient IDs. Remaining markers require separate producer review.
No raw content, mailbox, recipient/actor IDs, or URLs are returned; the numeric
cursor is for a private internal caller, not a public endpoint.

The high watermark bounds the scan, not a consistent snapshot across transactions.
Repeat under the approved maintenance policy if concurrent writes occurred.
The original 06a slice introduced no update/delete, migration, production scan,
CLI, HTTP route, or automatic task.
Physical cleanup is a later separately tested change: it must revalidate bindings,
current actor identity and canonical target, preserve recipients/event facts/read
state, handle missing sources, and distinguish system projections from user text.
Past logs, backups and exports are separate scope. No deployment.

The disposable PostgreSQL test checks sparse bounded ranges, marker detection,
inconsistent binding, empty/invalid input and unchanged stored content. It runs
under the existing E-08 filter in the foundation PostgreSQL lane.

## AUTH-PROFILE-06d — bounded operator invocation (read-only)

The operator example reuses the 06a repository methods; it adds no second
SQL inventory implementation or permission to repair. Every watermark or
batch operation runs in a read-only PostgreSQL transaction with a 500 ms
lock timeout and a 2 s statement timeout. Use a dedicated SELECT-only
role with the necessary access to notifications and event bindings.
Set TOR_NOTIFICATION_AUDIT_DATABASE_URL through a protected operator
environment. The example never reads the application's ordinary DSN.

On an explicitly approved host/database, build the exact accepted revision
before invoking the example:

```sh
cargo run --locked -p tor-social --example notification_privacy_audit -- watermark
cargo run --locked -p tor-social --example notification_privacy_audit -- scan 0 12345 1000
```

Replace 12345 with the actual captured through_id; it is only an example.
Pass the private last_scanned_id as the next after_id with the same
through_id. One invocation reads one page (1..1000 rows); no loop or
automatic scheduler. complete=true means the current bounded pass reached
its upper bound or an empty page, not that no historical private data exists.
Accumulate only scanned, marked, actor_event_matched and unmatched counts
in shared reports. Keep numeric cursors in the restricted operator record.
A failed command returns nonzero with a fixed redacted diagnostic; do not
advance the cursor. Repeat from zero under approved maintenance policy
if concurrent writes can have appeared behind the cursor. A marker is
not proof of disclosure and a match is not permission to repair.

CI runs the argument/output tests, an isolated PostgreSQL invocation and
the E-08 lock-contention/retry test. No production scan, repair, archive
deletion, new dependency, migration, public route or deployment is included.
