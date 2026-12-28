# RUST-MODERN-03D / I-02 — combined compatibility verification (S062)

This is a draft diagnostic integration candidate, not an accepted release.
Keep Edition 2021 and the existing pinned Rust 1.100.1 while measuring
the combined compatibility diagnostics. Preserve the independent PRs until
the combined result is accepted; do not merge this draft or deploy.

## Input snapshots

Main: 8f07eac5a183967645e4f59e5979b89cea8a864c

| PR | Purpose | Exact head | Files |
| --- | --- | --- | ---: |
| #1638 | Read-only compiler audit | cb2b181e3315441448f0b08fc2766bee24893a12 | 5 |
| #1641 | Edition scope/capture fixes | 561d404c0e9a8cc67679204f454ca1b70f5d3761 | 5 |
| #1643 | Isolated test environment | b0b9d55f91980f754e549db4060b0c0cc9c6d34b | 33 |
| #1647 | Temporary destruction boundaries | d33543a40903f6ba30c6fc40a1b864bf4a796fe2 | 102 |

All four compare bases are the stated main; the 145 changed paths are
disjoint. The combined tree retains their exact blobs and the independent
main changes. The integration commit records their parent SHAs.

## Refreshed baseline before changes

Audit 48298878880, production job 148285509577:
7391 unique diagnostics; edition compatibility 205, resource lifetime 57,
memory/work 332, numeric 931, syntax/API 895. Original baseline was 7325
diagnostics and 204 edition compatibility coordinates.

The extra edition diagnostic is tail_expr_drop_order in
crates/storage/src/repositories/encrypted_pack_s3.rs:70. This candidate
also completes/drops its existing timeout future before returning the proof.
Retain the acquired proof semaphore, 30-second budget, conditional PUT,
independent complete GET, length/encoding checks, bounded body read,
ciphertext verification and original timeout/inner error mapping.
No additional I/O or changed authorization behavior.

## Acceptance

1. Run the existing independent inventory and three compiler profiles on
   the actual integrated snapshot. All jobs must finish; inspect the actual
   edition compatibility rows and fix any remaining/new diagnostics.
2. Run required repository and integration checks on the final candidate.
   A successful advisory audit alone does not certify behavior.
3. Only after compatibility is demonstrated, change the workspace edition
   in a separately reviewed migration. Do not mix resolver/dependency
   upgrades or unrelated optimization into the edition switch.
4. Retain the original PR history. Do not close a source package as
   superseded until its exact changes are verified in the accepted main.
5. No deployment without separately approved main SHA.

The present work is not a measured runtime speedup. The previous 204/204
coverage count described prepared source changes, not a clean compiler run.
