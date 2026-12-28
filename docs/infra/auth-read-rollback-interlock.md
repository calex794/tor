# AUTH-READ automatic rollback interlock

The existing root cutover rollback hook may restore an executable only
when local PostgreSQL 18 catalog metadata proves the validated, enforced
open-only books_guest_read_rollout_closed constraint with the exact
guest_read_mode = 'open' predicate. Counting restricted books is not
sufficient: a schema allowing restricted writes is already incompatible
with an unreviewed older reader.

The query uses local postgres credentials via peer authentication, has an
eight-second process budget, and accepts only the exact true result.
Missing table/constraint, disabled or unvalidated enforcement, wrong
predicate, database failure and unexpected output all refuse rollback.
The hook leaves the current executable pointer unchanged and attempts
to stop the service; a failed stop has a separate non-success diagnostic.
It performs no data writes. When the verified fence remains installed,
the existing readiness-checked rollback behaviour is retained.

This is intentionally conservative: after any future removal of the
constraint, automatic rollback is prohibited even to a newer binary.
The next compatible recovery must be reviewed explicitly. The current
release executor's exact-main/forward ancestry checks are independent;
this interlock does not certify forward binaries or alternative/manual
root commands. Install and accept it before permitting policy activation.
Serialize any future activation migration with the release lock and
stop all serving/worker processes as required. Do not remove the fence
in this PR. No production service or environment is modified.

The independently installed v2 executor's normal and outage restore
methods enforce the same predicate before switching the pointer (even a
stopped pointer may be started on reboot). A missing fence stops the
service, verifies the stopped state and raises an error, preserving
the recovery journal rather than recording a verified rollback.
An explicit compatible upgrade of the root-installed v2 module is needed
before the production fence can be removed; a regular app bundle alone
does not replace this trusted helper.

Architecture tests exercise both real implementations with controlled
database results and fake systemctl, including query parity, no pointer
switch and a distinct stop-failure diagnostic. The guarded disposable
VM now requires AUTH_READ_ROLLBACK_CATALOG_PASS: real installed open-only
fence checked read-only in the service database; missing table, absent,
unvalidated, validated and wrong constraints tested in an independent
temporary DB with the actual SQL and shell. That database is dropped
in finally. No constraint in the service DB is changed. All VM/CI
results must be accepted before operational use.
