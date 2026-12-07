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

Architecture tests exercise the real shell function with a stubbed
database result and fake systemctl. Live PostgreSQL catalog predicate
and disposable VM acceptance must still be confirmed in CI.
