# AUTH-PROFILE-06b — bounded canonical snapshot repair

A-06/E-08, S004/S015. Stacked draft on the read-only inventory #1384.
No runtime caller, public endpoint, automatic task, migration or production use.
Acceptance of the inventory and full tests of this slice are required first.

Only marker-bearing system notification rows can enter the write transaction.
Reuse the inventory's static markers and eight event/category/binding predicates.
Additionally require version-1 source events and their actual user_notifications
delivery receipt. Reject invalid object IDs, friendship targets inconsistent with
the source actor and chapter targets inconsistent with the source aggregate.
No changes to user-authored text or event rows. Other producers and unmatched
markers remain separate inventory/review work.

The operator supplies the same bounded primary-key interval as the inventory.
A transaction captures at most 100 exact IDs, locks eligible snapshot rows in ID
order, builds replacements with the existing actor renderer and updates title,
body and URL in one statement. The active public name and claimed handle come
from the current actor, never the stale snapshot. A missing/inactive safe name
falls back to the existing neutral label. No recipients, actors, source event
IDs, categories, timestamps, read flags, delivery receipts or permissions change.
Existing read-time visibility guards remain authoritative.

Local row-lock and statement timeouts are 500 ms and 2 s. A timeout rolls back
the entire batch; never skip locked candidates or advance an errored cursor.
The high watermark is not a cross-transaction snapshot; run the read-only
inventory again after a pass and resolve unmatched/malformed rows separately.
A second repair of a successfully replaced snapshot is a no-op. No raw text,
mailbox or user IDs are returned by this internal API.

The PostgreSQL E-08 test covers real mail/friendship source events, lock
contention/rollback, mismatched actor binding, bounded batches, metadata
equality, canonical stored URLs, recipient scoping and replay. No production
scan, cleanup or deployment. Logical replacement is not physical removal from
WAL, backups, logs or exports; those require independent approved procedures.

## AUTH-PROFILE-06e — explicit operator repair invocation

Use only after an independently approved read-only inventory, verified
restorable backup, confirmed target identity and explicit operator approval
for this maintenance interval. The example is not an HTTP endpoint, service
worker or release startup action. Use a short-lived dedicated DB login with
required SELECT/row-lock privileges and UPDATE only for the three snapshot
columns where PostgreSQL permissions permit. Never use a database superuser;
review effective grants, including inherited privileges and RLS, on the
target beforehand. Revoke the temporary privileges after maintenance.

Set TOR_NOTIFICATION_REPAIR_DATABASE_URL in the protected operator
environment. This is separate from the read-only audit DSN and application
DSN. The tool does not read those other settings. Run one bounded batch on
the explicitly approved host, using the inventory's fixed high watermark:

```sh
cargo run --locked -p tor-social --example notification_privacy_repair -- apply-reviewed-batch 0 12345 100 --backup-reviewed
```

12345 is illustrative, not a production watermark. The literal
--backup-reviewed confirms an operator decision; it does not verify a backup,
host identity, grants or authorization by itself. Do not execute it until
those prerequisites have been proven outside the tool.

Each invocation validates the range and limit before opening its single
connection. It invokes only the already accepted canonical repair method
with its transaction, lock and statement timeouts; it does not duplicate
SQL or expose any broader update, delete or automatic scan. On success
the report includes aggregate scanned/eligible/repaired counts and the
private numeric cursor. Preserve the same high watermark and only advance
the cursor on confirmed success. On any failure, including uncertainty
about the commit acknowledgement, retain the prior cursor and re-inventory
or retry the same interval; never skip rows. An empty page or reaching the
watermark ends this pass, not the independent archive/erasure review.

Repeat the read-only inventory after completing the approved interval.
Remaining marked/malformed or unmatched rows require separate review.
Keep numeric cursors private and publish aggregate evidence only.

Unit checks cover the explicit command and confirmation, invalid bounds
and fixed output. A disposable PG test exercises the operator invocation
against a genuine system-generated notification, checks the read-only
inventory before/after, preserves metadata and repeats the repair.
Automatic and manual foundation CI retain identical test coverage.
No production invocation, new dependency, migration, route, deployment
or archival deletion is authorized or performed by this change.
