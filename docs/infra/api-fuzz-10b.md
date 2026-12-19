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

The temporary draft diagnostic produced the exact Cargo.lock delta in
GitHub Actions run 48818603355, job 150101195889. Applied all 32 hunks
with exact original context; 235 -> 284 packages, no removed
package versions. Remove the diagnostic and retain strict locked metadata,
fetch, release controls and ASan build. Fresh exact-head CI is required;
no passing result is claimed yet. No production lock or code changes.
