# FLAGS-CLEANUP-06: verified canonical configuration transition

The runtime guard now has a read-only operator diagnostic:

    sudo bash ops/go-live-postgres-vps.sh --check-runtime-canonical

Run only from the accepted release on the dedicated VPS. It performs the
same protected-file, duplicate, syntax, key and dependency validation as
--check-runtime, then emits fixed filenames, line numbers and reviewed
flag names. Only known SEO scope replacement values are printed; never
credentials or the DB password. It does not rewrite files, query data,
deploy, change services, or enable functions. Exit 0 means the validated
profile has no suggested removals, replacements or blockers. Exit 1
means invalid input or unfinished canonical transition; inspect the
static markers to distinguish them.

Canonical plan removes six legacy selectors when safe and two redundant
dependency settings when the dependent profile already requires them.
Mail ingress flags are removed together; existing quota and launch
authorization stay unchanged. Legacy paid write without S3-only is a
blocker, never an implicit migration. Explicit S3-only, grant, PACK
reader, cutover, guest pilot, schedule and emergency choices remain
independent. If the optional runtime file would become empty, a note
identifies the need to handle the runtime/drop-in pair together; no
automatic deletion is performed.

SEO now has an equivalent named scope for the previously retained
book-public + chapter-prewarm (without chapter HTTP) combination:
public-books-prepare. All accepted staged public combinations have
a behavior-preserving conversion. public with no approvals remains
valid, as does pilot. The command never chooses a stronger scope than
the validated existing profile.

Before removing compatibility code:
1. Run the new guard on the actual deployment and review all blockers.
2. Keep the prior protected configuration and binary for rollback.
3. Apply only the reviewed changes using the established operator
   configuration process; re-run both guard checks.
4. Verify exact live runtime, restart and rollback acceptance. Never
   assume a CI-only fixture establishes production configuration.
5. Remove obsolete names from startup and the guard only after
   all deployed profiles are canonical and rollback is compatible.

Tests run the actual embedded VPS guard, including the complete combined
profile, all legal legacy SEO scopes, split files, unchanged bytes,
empty optional file warning, explicit zero, legacy writer blocker, and
invalid profiles. No actual VPS inspection, file edits or physical
runtime alias removal in this PR. No new environment switch.

The proposed in-memory configuration is revalidated by the same guard
before any edit advice is printed. The exhaustive synthetic matrix checks
accepted legacy/named SEO, mail, paid, PACK and pilot dependency profiles
against independent effective-behavior signatures and verifies idempotence.
A failed second validation produces a static blocker, not edit advice.

Explicit standalone SEO prewarm is preserved even if DROP-U is later
stopped; inferred preparation remains dependent. Removed redundant PACK
and guest-prefix selectors need to be set explicitly if a future operator
wants standalone strict execution after disabling their parent capability.
