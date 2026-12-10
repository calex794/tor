# RUST-SYNTAX-06D — Mail const review and 06C reconciliation

## Evidence and decision

Accepted main 1f36053b7536faaa20b301bcb704d6834f4f8f63, exact Production audit 48539166893,
artifact 16401364166: syntax/API 762, const 509, cargo exit 0.
Deduplicated primary const candidates from raw cargo.jsonl:
Social 21, Search 22, Traffic behavior 31, Mail 33, matching
original artifact 16354406272. Review the function bodies and
retain all 33 Mail candidates. No const qualifier is required for
runtime grants, sealed profile or quota evidence, live database
and service resources, committed receipts or policy decisions.
Const is an API commitment, not an authorization or performance
optimization. No mail production or test source changes.

Paths relative to crates/mail/src/, coordinates from current
Production artifact. 20 accessors/evidence/receipt functions,
10 runtime constructors and 3 runtime policy mappings.

| Path | Lines | Count | Reason |
| --- | --- | ---: | --- |
| domain/launch/operator_test.rs | 15 | 1 | Runtime operator grant actor |
| domain/launch.rs | 48,56,60,111,133,218,278 | 7 | Runtime review snapshot, grant, activation evidence and claim accessors |
| domain/postbox_profile/mod.rs | 218,222,226 | 3 | Sealed runtime profile identity, revision and key version |
| domain/quota.rs | 35,39,43,47,55 | 5 | Opaque signed quota evidence and proof-bound source descriptors |
| domain/suppression.rs | 35 | 1 | Runtime verified feedback suppression policy |
| repositories/cost.rs | 17 | 1 | Runtime PgPool constructor |
| repositories/launch/delivery.rs | 21 | 1 | Runtime borrowed recipient/code/signer constructor |
| repositories/launch/operator_test/reservation.rs | 40,44 | 2 | Committed operator-test receipt and generation accessor |
| repositories/launch/operator_test.rs | 27 | 1 | Runtime sealed profile accessor |
| repositories/launch.rs | 27 | 1 | Runtime PgPool constructor |
| repositories/postbox_feedback.rs | 49 | 1 | Runtime PgPool constructor |
| repositories/postbox_profile.rs | 36 | 1 | Runtime PgPool constructor |
| repositories/quota.rs | 18 | 1 | Runtime PgPool constructor |
| repositories/suppression.rs | 13 | 1 | Runtime PgPool constructor |
| repositories/mod.rs | 25 | 1 | Runtime PgPool constructor |
| services/dispatch/policy.rs | 14 | 1 | Runtime scheduling and proof-generation policy |
| services/dispatch/source.rs | 18,130 | 2 | Runtime source ownership constructor and resolved mailbox accessor |
| services/operator_test.rs | 52 | 1 | Runtime launch, fence, and key resources |
| services/postbox/mod.rs | 75 | 1 | Runtime terminal SMTP outcome policy |

## Resolve overlapping candidates

#1726 65ee3fc17a86cb1b1253918b1ca49d2477df7112 and #1727 5c7c26f868d1b102d6dc3e75e2667978f98273a9 overlap in five Search Rust
files and two documentation paths. The selected shared Search
changes have identical production const qualifiers; use #1727's
exact source and tests, including its formatting. Prefer its
conservative retention of BookUrl::id and ChapterUrl::id: these
are runtime validated identities with no public const constructor.
The earlier #1726 proposals for these getters are withdrawn, not
additional removals. Do not retain duplicate tests. Include the
two stable bounded Traffic behavior indices and their regression
test from #1727. No changes to attribution, access, cursor grammar,
database, or runtime policies. All six Rust blobs from #1727
are preserved exactly. Preserve both source heads as parents.

Original const review: 173/529 classified (66 prior + 74 Social,
Search, Traffic + 33 Mail). 30 proposed removals (22 accepted,
eight pending), 143 deliberately retained, 356 outstanding.
Two newly surfaced policy candidates are separately retained.
Original overall Syntax/API: 536/892 classified; 140 proposed
removals (132 accepted, eight pending), 396 retained, 356 open.
Actual accepted Production baseline remains 762 syntax/API, 509
const; combined expected 754/501 if no newly eligible positions.
Counts are forecasts until fresh complete compiler evidence.
No local rustfmt or compiler. Require exact full integration,
rules, relevant isolated HTTP load and three-profile audit.
No release, deployment, lint suppressions, dependencies or SQL.
