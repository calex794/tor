# FUZZ-11B — generated PostgreSQL finance lifecycle

Base e6b400e8a61b9a23a166a0b2fd20af9799a90d6f. Reuse the existing disposable commerce test binary and
mandatory d_06_ selector in tools/ci_pg_runtime_acceptance.sh. Four fixed
seeds vary reservation size (100..200), additional chapter price
(100..250), refund/reservation ordering and posting position. The
independent model checks exact buyer wallet, reserved funds, available
funds, all journal rows and their running balances, immutable purchase
facts, refund/revocation/posting counts and paid-version readability
after each state change. Concurrent identical refund and payout calls
must have one new effect and one replay; competing new purchase keys
must have exactly one winner. A stale offer rolls back and the same key
remains usable. Reacquisition and historical replay must preserve old
financial facts and denied old rights. Only synthetic CI fixtures and
real repository methods are used; no actual transfer. Existing password
step-up acceptance is separate from the synthetic proof setup.

## Existing integration controls retained, not duplicated

- Single purchase and replay: slices_pg d_02_, d_03_.
- Batch atomicity and concurrent ownership: batch_checkout_pg d_s035_.
- Refund, first exposure, reacquisition and three-port concurrent
  contention: slices_pg d_06_ (including d06_multi_wallet_contention).
- Creator posting, reservation, maturity: d08_finance_pg d_08_, s038_.
- Internal payout reject, quote, debit, one-use proof and maturity:
  d09_payout_reject_pg, d09_payout_approval_quote_pg,
  d09_payout_posting_pg, d09_payout_mature_pg.
- HTTP step-up and payout default-off/opt-in: existing s039 web selectors.

These are real tests and configured invocations, not a claim that every
test executed on the new exact head. Require Integration CI and the
FUZZ-11B_OK receipt; inspect any failure before acceptance. No new
coverage-guided engine, dependency, production source, workflow or
deployment changes. This is a bounded model-based integration campaign,
not libFuzzer coverage. Continue FUZZ-12 after acceptance; leave broader
operation sequences to FUZZ-14 rather than duplicate all existing cases.

The lifecycle module is nested under the existing d06_repurchase test
module to leave the 1000-line slices_pg root unchanged. Initial CI
rejected the root-size expansion (1002 > 1000); actual execution has
not been established yet. Resynchronized against main 7461045436f9edfe12c3d9fcc2836a157dc790cb.
