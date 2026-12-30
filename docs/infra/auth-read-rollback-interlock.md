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

## Compatible general-scope recovery (AUTH-READ final admission)

The v2 root coordinator now retains the original open-only predicate and
adds a separate, narrow recovery path. It requires the exact validated,
enforced general constraint (no closed or pilot marker), the exact previous
40-character SHA in a root-owned 0600 single-link approval file
`/etc/tor/auth-read-compatible-releases` inside the root-private 0700 /etc/tor
directory, and a fresh verification of the full signed v2 bundle at the
canonical retained release path. Each approved SHA is one newline-terminated
line; duplicates, invalid syntax, symlinks, hardlinks and unsafe permissions
refuse admission. Ancestry, a healthy HTTP response or a candidate assertion
alone does not approve compatibility. No policy rows or history are changed.

The signed go-live shell's open-only rollback remains unchanged; if it
stops the service, the upgraded v2 coordinator independently checks the
previous target before restoring the pointer and doing the existing unit,
edge, process identity and readiness checks. The root-only outage recovery
path uses the same approval, but never restarts its old stopped binary.

Before the general SQL transition, install the independently reviewed new
root module from the exact accepted immutable main SHA under the existing
release lock, with no pending transaction. Do not use the incoming bundle
or a mutable branch as the source of root helper code. Confirm the currently
installed helper and new source hashes, retain the previous helper privately,
and replace only `release_executor_v2.py` atomically; preserve all other
trusted modules and the fixed one-SHA sudo wrapper. The normal application
release does not perform this upgrade. Approve only the exact active,
verified compatible signed SHA after its full main CI and live readiness.
For subsequent deploys, review and add the exact newly installed compatible
SHA under the release lock before relying on it as a rollback target. Do not
approve the whole ancestry. Unapproved targets remain fail-closed. The
operator may use the existing root recovery command after investigating a
failed transaction; the original closed fence may be restored only when
owners have explicitly returned all restricted books to open.
