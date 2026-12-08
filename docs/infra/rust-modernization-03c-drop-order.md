# RUST-MODERN-03C / I-02 — explicit temporary destruction boundaries (S062)

First production slice on main 09517c129f1474fd980d4a34f72091aa7468d0bf. The initial production audit
(#1638) reported 147 tail_expr_drop_order locations. This slice addresses 23
baseline diagnostic locations in 18 source files; exact reduction must be
verified by rustc.

## Review and intent

- Completed SQLx commit futures: finish the commit and map errors before
  returning success. No changes to SQL, isolation, commit/rollback policy.
- Borrowed connection / preview transaction: await to completion, then release
  the connection or read-only transaction explicitly before returning its
  owned result. The preview still does not commit.
- Entitlement and refund preflight: finish the awaited result before matching
  or constructing the quote. Validate the target version before the refund
  gate, as before. No change to payment, authorization, price or version rules.
- Mail: drop the completed or cancelled timeout future while the dispatch
  serialization guard, operator grant, connection and zeroizing message
  buffer remain in scope. Keep original timeout and failure mapping.
- Storage: finish the exact-version proof and final PACK authorization before
  using their owned result. No new read or retry; the final authorization
  comparison still precedes delivery of any source.
- Background workers: await/receive the result before matching, without
  changing timeouts, worker loop transitions or shutdown conditions.

This intentionally makes temporary cleanup explicit and earlier where the
future has completed or has been cancelled by its existing deadline. Do not
claim identical destructor scheduling or runtime performance until tested.
No new allocations, dependencies, unsafe code, SQL statements, features,
release, manifest or Edition changes.

## Diagnostic targets

| Crate | Baseline locations |
| --- | ---: |
| books | 3 |
| commerce | 5 |
| mail | 8 |
| storage | 4 |
| reading | 1 |
| traffic_behavior | 2 |
| Total | 23 |

## Acceptance and remaining work

Existing Repository rules, formatting, Clippy, workspace tests, PG/S3/HTTP,
mail transport and worker acceptance must pass. Run the independent #1638
audit on the combined modernization snapshot after integration; report actual
compiler diagnostic reductions per feature profile. No blanket lint allow
and no mechanical rewriting of unmatched or ambiguous cases. Do not merge
or deploy while required checks fail. Review remaining test and web locations
in separate bounded groups.
