# FUZZ-04B3 — critical boundary traces and exact queue reconciliation

Reviewed source at 98da087ef33f9d196d158a33da53aa7d87d0bf05. Eight additional families: registration,
recovery, revenue allocation, creator payout posting, registration
moderation, reading sync, recommendation feedback, public search.
Registration/recovery, payout and moderation are prioritized P0;
recommendation feedback and search P1. Existing coverage claims remain
partial and the new families have no dedicated coverage-guided target.

| Family | Priority | Next |
| --- | --- | --- |
| registration_validation | P0 | FUZZ-10: structured mailbox/name/password inputs, independent acceptance and normalization checks; integration for identity uniqueness and delivery. |
| password_recovery | P0 | FUZZ-10/14: real password validation, token grammar and reference recovery-state transitions; PG checks concurrent consume, credential change and revocation. |
| purchase_revenue_allocation | P0 | FUZZ-11: real allocation and hold functions; i128 independent conservation, permutation and remainder oracle; PG verifies immutable posting and reversal. |
| creator_payout_posting | P0 | FUZZ-11/14: pure payout amount and proof-binding rules with independent i128 oracle, real DB integration for materialization, replay and debit. |
| book_registration_moderation | P0 | FUZZ-14/15: actual pure transition rules with role/revision/status model after safe test boundary; PG corroborates self-review denial and atomic decision. |
| reading_progress_sync | P0 | FUZZ-06/15: check existing reader_manifest scope, then exercise real sync/progress validators with Unicode and independent completion oracle; integrate revision/ownership tests. |
| recommendation_feedback | P1 | FUZZ-15: real ID/token/revision validators and preference-transition oracle; verify live exclusion, idempotency, privacy and retention in PG. |
| public_search_filters_and_cursor | P1 | FUZZ-15: real search normalization and cursor roundtrip/rejection; compare canonical values and exercise extreme IDs and Unicode; PG checks pagination/filter consistency. |

The shared registry now contains 30 families, 81
source files, 367 source anchors and 25 explicit
HTTP bindings. Four previous import/media/mail bindings were linked
directly rather than inferred from path similarity. Source anchors must
pass the existing architecture checks on this commit.

The new reconciliation command consumes FUZZ-04A's source-derived
inventory and the manual review registry. It accounts for every current
HTTP binding, rejects stale identity/policy and duplicate mappings,
retains separate handler identities, and reports the pending queue by
priority. Lexical signals in files with a reviewed trace are only
file-associated, not individually reviewed or covered; every lexical
signal stays pending. No row is discarded or marked complete based on
filename, module or regex. This is bookkeeping, not final attack-surface
closure. Full route and signal reconciliation and runtime boundary review
remain open; CI emits the actual summary.

Run:
    python3 tools/fuzz_review_reconcile.py > /tmp/tor-fuzz-review.json
    python3 -m unittest discover -s tests/architecture -p 'test_fuzz_review_reconcile.py'

Next: use the pending priority queue, consolidate repeated paths to the
same real production rules, and start FUZZ-05 passports for confirmed
high-impact targets without requiring every low-risk handler to become
its own target. No new engines, runtime changes, dependencies or deploy.
