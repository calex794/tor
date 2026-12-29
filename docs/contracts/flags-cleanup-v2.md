# FLAGS-CLEANUP-01: production switch inventory and managed mail

The goal is fewer independent operational decisions, not fewer security
checks. See the machine-readable [catalog](runtime-switches-v2.json).
The current VPS validator admits 28 configurable booleans, plus its
fixed auth/demo service settings and SEO mode. Existing product,
security and operational controls are not all interchangeable.

## Implemented first reduction

Normal managed mail configuration after this release:

    TOR_MAIL_DISPATCH_WORKER_ENABLED=1

Omit BOTH old ingress selectors (TOR_PASSWORD_RESET_ENABLED and
TOR_PASSWORD_RESET_QUEUE_ENABLED). They remain accepted compatibility
inputs; a partial explicit legacy selection remains invalid in the
production guard. The complete historical three-flag configuration works
unchanged. Unset worker leaves mail off. Exact old queue-only and
loopback test MTA modes remain available only in their existing contexts.

This does not arm outbound delivery. The same quota and profile keys,
HTTPS, authenticated PostgreSQL, bounded shutdown, and fresh process
operator launch fence are still required. Capture, registration and
support reply switches retain their independent purpose restrictions.
No provider credentials are created or changed.

The canonical VPS profile has 26 non-alias boolean names instead of
28; the actual validator still accepts all 28. Do not remove legacy
settings on the running VPS until the new binary and guard have passed
acceptance. Keep the prior configuration securely available for rollback
to earlier binaries/guards, which do not understand the shorthand.
This PR does not edit the live VPS or enable mail.

## Inventory and next packages

Run `python3 tools/audit_runtime_flags.py` or add `--json` for all
tracked reference locations. It prints names and locations only, never
environment values. The guarded count is exact; lexical candidates
outside the guard are not proven independent runtime flags. CI checks the
catalog against the actual embedded VPS validator and scans tracked files.
Runtime flags, feature compile options, test-only switches and historical
contract names must not be conflated.

1. FLAGS-CLEANUP-02: inspect actual read sites for every remaining
   candidate, including retired FLOW collection, G09, CDN and shadow
   modes; distinguish dead, compatibility and true emergency switches.
2. FLAGS-CLEANUP-03: converge default-on product availability with
   explicit readiness and health; migrate operator product choices to
   the existing admin policy system only after permission/audit tests.
3. FLAGS-CLEANUP-04: consolidate paid/PACK only after proven historical
   edition coverage, verified backfill and rollback. Keep read access
   for existing purchases independent from write/sale stops.
4. FLAGS-CLEANUP-05: consolidate SEO readiness using actual schema,
   storage, generation and proof checks; preserve separate prewarm and
   public admission until the replacement is proven.
5. FLAGS-CLEANUP-06: remove compatibility names after a release cycle
   and verified config migration; audit fail-closed settings and rollback.

Do not ship new permanent per-algorithm flags. SCHEDULE-JITTER-01 (#1947)
used a temporary opt-in for functional/combined-load acceptance.
The consolidated release #1952 obtained the joint proof on e6845f41 and
makes jitter ordinary managed schedule behavior without adding a VPS
allowlist entry. Final exact-head CI and deployment evidence remain
separate requirements; existing worker emergency-stop gates remain.

No invented final flag count or declaration that every candidate is
unused. Each proposed retirement has a testable precondition in the
catalog. Production configuration remains unchanged.
