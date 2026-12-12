# RUST-SYNTAX-06G — Books const review

## Evidence and scope

Production audit 48548467675, artifact 16407426381, tested
merge 61e67afa6bd18bcdd70e309c9bf70fb0aab0e39a and accepted
main b4081b20e3889a9fbddcfc8b00585eba65d753ef share tree
6fd85916f1e4362bf9820359f499c2c8fb3807f5.
Integration 25/25, five successful workflows. Production
syntax/API 746, missing_const_for_fn 493, numeric 413,
memory/work 69, resource lifetime 38, cargo exit 0.
Read review-queue.json and deduplicated primary source spans
of cargo.jsonl for all 55 Books missing_const_for_fn coordinates.
Selected source anchors uniquely matched on accepted main.

Seven fixed representation mappings are made const. Leave
runtime authorization, policy, evidence, validation and resource
constructors as ordinary functions. Const is an intentional
API contract and does not imply a runtime speedup.

## Selected conversions (7)

Paths relative to crates/books/.

| Path | Original lines | Count | Contract |
| --- | ---: | ---: | --- |
| src/repositories/cover_publications.rs | 59 | 1 | Fixed public-cover variant labels |
| src/repositories/cover_slots.rs | 183 | 1 | Fixed cover-slot labels |
| src/repositories/free_expected_inventory.rs | 48,55 | 2 | Fixed private namespace labels and prefixes |
| src/repositories/free_inventory_cycles.rs | 17 | 1 | Fixed read-only inventory direction labels |
| src/repositories/translation_team_analytics.rs | 30 | 1 | Fixed reporting period codes, not duration policy |
| src/services/authoring.rs | 242 | 1 | Fixed free/paid labels, not access or price policy |

Production functions change only by adding const qualifiers.
Add three unit tests and strengthen three existing tests using
actual const initializers. Verify all mapped values and preserve
existing invalid-input and price assertions. The external
cover_publications test module is retained. The authoring source
file is exactly 600 lines; no source file exceeds the existing cap.
No query, cover publication, paid-access, price, import,
storage, reconciliation, or authorization behavior changes.

## Intentional retention (48)

| Path | Original lines | Count | Reason |
| --- | ---: | ---: | --- |
| src/domain/mod.rs | 97,101,109 | 3 | Runtime book identity/key/visibility evidence |
| src/repositories/admin_paid_assets.rs | 16 | 1 | PgPool constructor |
| src/repositories/admin_unsealed_text.rs | 13 | 1 | PgPool constructor |
| src/repositories/book_members.rs | 14,23 | 2 | Collaborator-role authorization policy and PgPool constructor |
| src/repositories/cover_private_cleanup.rs | 19 | 1 | PgPool constructor |
| src/repositories/cover_publication_ops.rs | 25 | 1 | PgPool constructor |
| src/repositories/cover_publications.rs | 55 | 1 | PgPool constructor |
| src/repositories/cover_review.rs | 71 | 1 | PgPool constructor |
| src/repositories/cover_slots.rs | 10 | 1 | PgPool constructor |
| src/repositories/cover_source_cleanup.rs | 18 | 1 | PgPool constructor |
| src/repositories/free_expected_inventory.rs | 88 | 1 | PgPool constructor |
| src/repositories/free_inventory_cycles.rs | 106 | 1 | PgPool constructor |
| src/repositories/free_key_quarantine.rs | 22,101 | 2 | Runtime author error policy and PgPool constructor |
| src/repositories/free_observed_reconcile.rs | 79 | 1 | PgPool constructor |
| src/repositories/free_pack_attach.rs | 19 | 1 | PgPool constructor |
| src/repositories/free_s3_publish.rs | 48,52 | 2 | PgPool construction and borrow |
| src/repositories/guest_prefix.rs | 65 | 1 | PgPool constructor |
| src/repositories/guest_prefix/queue.rs | 48 | 1 | Live exact target evidence |
| src/repositories/owner_transfer/verified.rs | 65 | 1 | PgPool constructor |
| src/repositories/paid_assets.rs | 28 | 1 | PgPool constructor |
| src/repositories/paid_storage.rs | 71 | 1 | PgPool constructor |
| src/repositories/paid_storage/admin_delivery.rs | 17 | 1 | PgPool constructor |
| src/repositories/personal_books.rs | 14,208 | 2 | PgPool constructor and runtime actor validation |
| src/repositories/postgres.rs | 102,231 | 2 | PgPool constructors |
| src/repositories/postgres/book_creation.rs | 16 | 1 | Runtime team-to-author error policy |
| src/repositories/postgres/book_display_order.rs | 154 | 1 | Runtime rank error policy |
| src/repositories/recommendation_policy.rs | 31 | 1 | PgPool constructor |
| src/repositories/revenue_shares.rs | 44 | 1 | PgPool constructor |
| src/repositories/shadow.rs | 22 | 1 | PgPool constructor |
| src/repositories/translation_team_analytics.rs | 23,110 | 2 | Runtime reporting-window policy and PgPool constructor |
| src/repositories/translation_team_books.rs | 48 | 1 | PgPool constructor |
| src/repositories/translation_team_invites.rs | 37 | 1 | PgPool constructor |
| src/repositories/translation_teams.rs | 63 | 1 | PgPool constructor |
| src/services/paid_free_opening.rs | 25,29,90 | 3 | Validated runtime scheduling evidence |
| src/services/paid_opening_selection.rs | 59 | 1 | Runtime effective paid-opening configuration and validation policy |
| src/services/translation_teams.rs | 12,26 | 2 | Runtime repository service constructor and actor validation |
| tests/free_published_edit_pg/guest_prefix_sweep.rs | 42 | 1 | Runtime fixture |

## Accounting and acceptance

55 original candidates classified; seven proposed removals,
48 retained. Original const queue through pending 06F and 06G:
417/529 classified, 53 proposed (39 accepted, 14 pending),
364 retained, 112 outstanding. Original overall syntax:
780/892 classified; 163 proposed (149 accepted, 14 pending),
617 retained, 112 outstanding. Three new policy/state candidates
remain separately tracked. Accepted actual syntax/API 746,
const 493; standalone 06G forecast 739/486, combined with
#1729 forecast 732/479, conditional on fresh compiler evidence.
Reconcile the append-only audit index with #1729 before combined
acceptance. Require exact full Integration CI, repository rules
and three-profile modernization audit. Local compiler/rustfmt
not checked. No dependencies, SQL, schema, lint suppression,
deployment or performance claim.
