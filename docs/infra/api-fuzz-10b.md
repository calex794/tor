# FUZZ-10B: account validation

Stacked on FUZZ-10A at 17060bea03345a91fe1ec7f0b8d7a1d048e5e354. Use the real accounts crate,
not copied validation or network-backed account services. The target checks
synthetic mailbox normalization, public registration, explicit name privacy,
legacy login, password reset and password change with structured positive
and negative controls. General Unicode IDNA acceptance is not independently
reimplemented; check normalized identity, output invariants and exact
ASCII/IDNA boundary samples. No password hashing, DNS, database, external
requests or real accounts. Omitted-name RNG and reset/session state are
separate. Existing ASan smoke parameters remain unchanged.

## Dependency acceptance

The isolated fuzz lock does not yet include tor-accounts. The root lock and
fuzz lock use different compatible transitive versions (notably rand and
uuid). Do not manually copy the root lock or pretend a guessed closure is
verified. The temporary branch-restricted draft diagnostic resolves the
real Cargo metadata, prints the lock delta and deliberately fails if any
tracked lock changes. It runs before the existing strict locked build;
no acceptance or successful coverage is claimed. Review and commit only
the isolated lock, remove the diagnostic, and require fresh exact-head
rules, instrumented fuzz, security and integration CI. No production
dependencies or application code changed, no deployment.
