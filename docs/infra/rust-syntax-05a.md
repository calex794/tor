# RUST-SYNTAX-05A — early returns with let-else

Production diagnostic source: run 48445263834, artifact 16354406272,
tested snapshot a00f816081cb45e0282453cc6331ab369ba54150,
tree c5579cb2491f9764a92f758c1f066ebb5e60ffc8 equal to accepted
main 7abf2f70fd5eccce4471480f8b882b97f4c0d014.
Read raw cargo.jsonl and deduplicate by primary file/line/column.
138 manual_let_else coordinates: web 129, discussions 4,
books 2, storage 2, mail 1. Review the first 29 sorted by path,
line and column (through web/src/auth/admin_s3.rs:71).
Recheck each exact original source blob before replacing a match.
27 proposed corrections in 20 Rust files; two intentional retentions.

## Changed locations

Original lines below, relative to crates/. Only replace a match
with one successful binding and a diverging fallback, keeping the
exact original success value, evaluation count and failure outcome.

| File | Lines | Count | Preserved behavior |
| --- | --- | ---: | --- |
| books/src/repositories/postgres/book_delayed_schedule/frontier.rs | 218 | 1 | Await explicit rollback before Conflict; rollback failure is Unavailable |
| books/src/repositories/postgres/book_delayed_schedule/release.rs | 114 | 1 | Same awaited rollback before releasing a claim; retain SKIP LOCKED rationale |
| discussions/src/repositories/paid_chapter_comments.rs | 78 | 1 | Transaction acquisition failure is Unavailable |
| discussions/src/repositories/public_book_comments.rs | 158,417 | 2 | Create/read-state transaction acquisition failures unchanged |
| discussions/src/repositories/public_chapter_comments.rs | 120 | 1 | Transaction acquisition failure unchanged |
| storage/src/repositories/reconciliation_body.rs | 191 | 1 | Await unavailable evidence before returning error |
| storage/src/repositories/reconciliation_reverse.rs | 189 | 1 | Same unavailable evidence, no changed object status classification |
| web/src/achievement_consumer.rs | 13 | 1 | Same warning and continue; no event loss or loop timing change intended |
| web/src/auth.rs | 467,502,562 | 3 | Registration 400, cover lookup 503, invalid signed ID conversion 404 |
| web/src/auth/account_form_http.rs | 296,445 | 2 | Same invalid invite response and failed-login telemetry |
| web/src/auth/account_home.rs | 38,42,55,61 | 4 | Same fail-closed 503 for replies, updates, achievements and resume lookup |
| web/src/auth/admin_creator_payouts.rs | 283 | 1 | Invalid form 422; CSRF and same-origin checks unchanged |
| web/src/auth/admin_creator_payouts/posting.rs | 78 | 1 | Invalid form 422; posting guards unchanged |
| web/src/auth/admin_entry/sessions.rs | 204 | 1 | Missing or unavailable hash stays 503; no proof bypass |
| web/src/auth/admin_mail_cost/activation.rs | 378 | 1 | Missing or unavailable snapshot stays 503; activation fence unchanged |
| web/src/auth/admin_mail_cost/mod.rs | 355 | 1 | Sealing failure stays 503; no change to sealed material or step-up |
| web/src/auth/admin_refund_review/approval.rs | 114 | 1 | Invalid form 422, original CSRF/order and refund authorization |
| web/src/auth/admin_refund_review/prepare.rs | 44 | 1 | Same invalid form response and guards |
| web/src/auth/admin_refund_review/rejection.rs | 117 | 1 | Same invalid form response and guards |
| web/src/auth/admin_s3.rs | 71 | 1 | Overview failure stays 503; private profile handling unchanged |

## Intentional retention

- mail/tests/quota_pg/postbox_profile/operator_test.rs:92:
  explicit match on the two concurrent reservation results documents
  the two allowed symmetric success/conflict outcomes more clearly
  than the nested or-pattern let-else. Preserve the exact-one witness.
- web/src/auth/account_home.rs:46: existing match constructs a temporary
  PgNotifications repository and awaits its method in the scrutinee.
  Keep the existing temporary lifetime boundary; no need to change
  ownership of the pool handle for a cosmetic rewrite.

No additional diagnostics are classified in this tranche.
Original manual_let_else review 29/138, 27 proposed removals,
two retained, 109 original coordinates remaining. Overall original
syntax/API queue 254/892 classified (including the other pending
packages, counting #1718/#1719 only once). 76 proposed removals
including nine accepted, 178 retained. Standalone expected
Production syntax/API 883 -> 856, manual_let_else 138 -> 111,
subject to full audit. No SQL, schema, policy, dependency, API,
lint allowance, release, or deployment changes. Existing regression
tests preserved; no new tests added in this source-only refactor.
Maximum changed Rust file size 587 lines. Local rustfmt and cargo
not available. Require exact full integration, repository rules
and three-profile advisory evidence. Reconcile shared evidence
index and any overlapping source changes when combining candidates;
no independent diagnostic count is accepted as a combined proof.
