# RUST-SYNTAX-06B — const domain contracts

## Evidence and scope

Original Production audit run 48445263834, artifact 16354406272,
exact accepted Syntax-01 main 7abf2f70fd5eccce4471480f8b882b97f4c0d014.
Read raw cargo.jsonl and deduplicate by primary file/line/column:
529 missing_const_for_fn diagnostics across 20 crates. The three
groups Accounts (12), Contracts (16), Discussions (18) contain 46.
Inspect each actual function and preserve runtime access policy,
configuration and resource lifetimes. Public const capability is
a deliberate API contract, not evidence of faster runtime execution.

## Selected conversions (16)

Original coordinates, paths relative to crates/.

| Path | Lines | Count | Reason |
| --- | --- | ---: | --- |
| accounts/src/domain/access_audit.rs | 12,32 | 2 | Stable audit event and user-agent labels |
| accounts/src/domain/access_level.rs | 11 | 1 | Stable persisted tier names, not an access decision |
| accounts/src/domain/auth_observation.rs | 17 | 1 | Stable authentication outcome labels |
| contracts/src/paid_delivery.rs | 24,31,125 | 3 | Positive ID validation/access and stable codec wire labels |
| discussions/src/domain/comments.rs | 21,41,53,65,69 | 5 | Typed ID getter, validated exact target constructors, target accessors |
| discussions/src/domain/mentions.rs | 24 | 1 | Fixed private ASCII handle-byte predicate |
| discussions/src/domain/spoilers.rs | 35 | 1 | Same private ASCII masking grammar |
| discussions/src/services/inbox.rs | 24,32 | 2 | Fixed inbox filter label and SQL read predicate mapping |

Only const qualifiers change in production. Add eight unit tests
using actual const initializers, asserting all original labels,
positive-ID boundaries, exact chapter edition identities and
invalid target rejection, ASCII boundaries and all three inbox
predicates. No change to constructors' validation or error variants.
The const comment target is still a descriptor, never a capability.
Do not alter runtime authorization, identity lookup, SQL, password
handling, trusted-actor derivation or data minimization.

## Intentional retention (30)

| Path | Original lines | Count | Reason |
| --- | --- | ---: | --- |
| accounts/src/repositories/email_ownership.rs | 29,35 | 2 | Runtime proof-bound mailbox revision and private digest |
| accounts/src/repositories/postgres.rs | 60,64 | 2 | Runtime PgPool ownership and borrow |
| accounts/src/repositories/recipient_dns/mod.rs | 46 | 1 | Mutable resolver configuration |
| accounts/src/services/recipient_preflight/mod.rs | 40 | 1 | Runtime recipient classification result |
| accounts/tests/referral_signup_decision_pg/mail_source.rs | 4 | 1 | Runtime signup fixture |
| accounts/tests/slices_pg/password_reset_mail.rs | 4 | 1 | Runtime reset fixture |
| contracts/src/access.rs | 25,29,52,89 | 4 | Access/entitlement decisions deliberately remain runtime policy |
| contracts/src/flow.rs | 136,167,217,221,225 | 5 | Aggregation/authority policy and runtime verified event evidence |
| contracts/src/guest_prefix.rs | 103 | 1 | Runtime computed text evidence |
| contracts/src/guest_reading.rs | 61,68 | 2 | Runtime persisted guest-policy descriptor |
| contracts/tests/flow_contract.rs | 13 | 1 | Runtime event fixture |
| discussions/src/domain/comments.rs | 226,252 | 2 | Inbox recipient and relation validation policy |
| discussions/src/repositories/inbox.rs | 18 | 1 | Runtime PgPool constructor |
| discussions/src/repositories/mentions.rs | 11 | 1 | Runtime PgPool constructor |
| discussions/src/repositories/paid_chapter_comments.rs | 60 | 1 | Runtime PgPool constructor |
| discussions/src/repositories/public_book_comments.rs | 115 | 1 | Runtime PgPool constructor |
| discussions/src/repositories/public_chapter_comments.rs | 101 | 1 | Runtime PgPool constructor |
| discussions/src/repositories/text_issues.rs | 84 | 1 | Runtime PgPool constructor |
| discussions/src/services/inbox.rs | 52 | 1 | Runtime repository service constructor |

## Accounting and gates

46/46 in this tranche: 16 proposed corrections, 30 retained.
With #1722 (06A), 66/529 original const candidates classified,
22 proposed removals, 44 retained; 463 outstanding. Across the
original Syntax/API queue 429/892 classified, 132 proposed
removals (9 accepted; 123 pending), 297 intentionally retained.
The combined Syntax-02 through 05 candidate #1714, exact head
2abdb1fa9b1e45f713d792dec87b3f2d22949447, Production audit run
48520965357 artifact 16393140690, confirms syntax/API 782 and
the original 529 missing_const_for_fn diagnostics. Its full
integration and REC acceptance are still pending. Standalone
06B expected syntax 867; after combining 02-06B expected 760,
subject to fresh exact-tree audit. Max changed Rust file size
401 lines. No dependencies, SQL, schema, policy, lint suppression,
deployment or performance claim. Local cargo/rustfmt unavailable.
Require full integration, repository rules and three audit profiles.
