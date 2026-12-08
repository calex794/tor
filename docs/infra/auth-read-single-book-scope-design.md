# AUTH-READ — single-book database fence (design; not activation)

Keep the migration-installed `books_guest_read_rollout_closed` CHECK in
all existing environments. This document proposes the next independent
acceptance package; it does not grant permission to execute DDL, change
the environment, deploy a binary or activate the editor.

## Proposed invariant

For an operator-approved existing book ID B (canonical positive bigint),
every other row in public.books must remain in mode open. The existing
guest-policy domain constraints and owner CAS/audit remain independent.

Use a validated and enforced CHECK with a fixed literal B, not a mutable
lookup table, application setting, session variable, trigger bypass or
function that reads another relation. For example, only in a dedicated
disposable fixture with B=42:

```sql
BEGIN;
SET LOCAL lock_timeout = '4s';
SET LOCAL statement_timeout = '30s';
LOCK TABLE public.books IN ACCESS EXCLUSIVE MODE;
ALTER TABLE public.books
    ADD CONSTRAINT books_guest_read_pilot_scope
    CHECK (guest_read_mode = 'open' OR id = '42'::bigint);
ALTER TABLE public.books DROP CONSTRAINT books_guest_read_rollout_closed;
COMMIT;
```

This example is not an executable production migration. Establish the
existing validated/enforced exact closed fence, confirm the approved
book exists and is eligible, and verify the actual canonical expression
in PostgreSQL 18 before admitting the transition. Add the narrower
constraint before removing the old one; both operations must commit
atomically. Use a reviewed privileged operator action under the existing
release lock, with serving/worker processes stopped as required. An
application role must not acquire DDL privileges. The numeric ID must
never come from an HTTP request.

## Startup admission and rollback

Extend B's read-only startup probe to require absence of the closed
fence AND presence of the exact validated, enforced single-book CHECK
matching the requested ID. Confirm the expression via actual PG18
catalog acceptance, not substring matching or a name-only check.
Retain eligible-book and verified runtime requirements. Missing,
unvalidated, unenforced, wrong-ID or altered constraints must refuse
startup. Do not mount the editor merely because the old fence is absent.

Keep the accepted automatic rollback interlock: a scoped fence is not
the original open-only fence, so older automatic restore is forbidden.
Verify installed root v2 helper separately. To end the pilot, use the
authorized owner CAS to return the selected book to open, preserve its
history, stop serving/worker processes as required, then atomically
restore the exact validated/enforced global closed fence before dropping
the scoped one. A remaining restricted row must abort restoration, not
be silently opened. Disable the editor and verify compatible recovery
before restarting. Never let a flag change bypass reader enforcement.

## Required disposable PG18 acceptance

- Closed fence denies restricted writes even for B.
- Scoped fence permits B and denies direct SQL INSERT/UPDATE for other
  IDs; ordinary open writes, PAID policy and audit semantics survive.
- Correct ID accepted only with actual exact scoped catalog predicate;
  no fence, wrong ID, wrong expression, NOT VALID, NOT ENFORCED rejected.
- Owner HTTP matrix, outsider/forged creation, stale CAS and real
  Chromium retain their existing checks.
- Failure to add/validate/restore leaves the prior fence intact.
- Normal and outage automatic rollback remain refused while scoped;
  restoring the original fence after an audited return to open admits
  the existing readiness-checked rollback path.

Before any actual production activation: exact-main 100k SEO load,
private origin/cache/TTL, compatible serving processes, installed root
rollback helper, explicit approval and an eligible selected book.

## Implementation candidate

The owner startup probe now requires the exact PG18 scoped predicate, and
only the isolated CI matrix exercises privileged constraint transitions.
The original migration and root rollback predicate remain unchanged.
The CI proof must include AUTH_READ_DB_SCOPE_PASS, in addition to the
owner and browser scenarios. Production execution remains unapproved.
