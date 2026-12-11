# FUZZ-04B2 — authorization and commerce boundaries

Reviewed source at d30ecc6f1c0b04f3028d980ab8f289166312065a. This tranche extends the existing
FUZZ-04B1 registry in the same PR #1746, rather than opening another
parallel integration queue. 9 additional families,
31 source files, 140 source anchors and
10 exact literal route bindings (including source, handler
and policy). Eight confirmed families have no dedicated coverage-guided
target; one domain candidate has not established external reachability.
The earlier deterministic HTTP/PG cases are preserved as integration
evidence; do not claim these areas have never been tested.

| Boundary | Evidence | Next |
| --- | --- | --- |
| login_identity_and_return | missing | FUZZ-10: target production login identity and allowlisted redirect normalization; verify idempotence, invalid inputs and canonical aliases. Keep credential verification and rate limits in isolated integration tests. |
| session_revocation_and_renewal | missing | FUZZ-10/14: model expiry, activity and revocation as commands with an independent state oracle, map pure rules to actual code; corroborate with existing PG tests. |
| direct_purchase_command | missing | FUZZ-11: exercise real MoneyMinor/LedgerDelta/IdempotencyKey/PurchaseCommand; independent i128 arithmetic and canonical intent oracle; retain PG replay, balance, rollback and concurrency controls. |
| batch_purchase_command | missing | FUZZ-11: generate bounded offer lists including duplicate IDs, reorderings, extreme integer totals and stale volume quote combinations; compare accepted totals and canonical identities to reference model. |
| grant_authority_and_direct_entitlement | missing | FUZZ-10: exhaust flag combinations and integer boundaries against independent policy table; verify no provenance fallthrough with isolated HTTP/PG controls. |
| refund_approval_and_rejection | missing | FUZZ-11/14: target actual pure swap/digest/arithmetic rules and independent transition oracle; verify one-time proofs, race with first exposure and atomic ledger reversals using PG. |
| layer_checkout_and_term_access | missing | FUZZ-10/11/14: target actual command validation, extract/test pure term decisions only with preserved SQL semantics and independent time model; use disposable PG for interval, rollover, composition and race behavior. |
| editorial_campaign_command | missing | FUZZ-15: structured command/date normalization target and reference schedule/state oracle; verify real eligibility, replay and transaction behavior in PG. |
| promo_offer_domain_candidate | candidate | Trace actual callers and feature state before deciding target/passport or documented exclusion. No live external provider requests. |

TOR's reviewed Layer model uses prepaid 30-day and lifetime terms;
no generic recurring external billing system is inferred. Editorial
campaigns in current source are explicitly nonfinancial. The external
promotion draft parser is a candidate until callers are verified.

The route mapping is deliberately limited to exact reviewed bindings,
not every related route. Do not use the mapped count as coverage.
Registration/recovery, other grant modes, payouts and allocations,
remaining refunds, frontend and operator surfaces, search,
recommendations and other candidates remain to be reconciled.
The same libFuzzer engine will exercise actual pure Rust rules with
reference oracles. Database, browser and infrastructure semantics
require isolated deterministic tests. No production changes, dependencies,
additional fuzz engines or deployment.

Run:
    python3 -m unittest discover -s tests/architecture -p test_fuzz_boundary_review.py

Source anchor checks are drift alarms, not proofs of runtime
reachability or actual test coverage. Require CI before acceptance.
