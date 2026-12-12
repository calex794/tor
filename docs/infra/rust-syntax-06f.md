# RUST-SYNTAX-06F — Commerce and Storage const review

## Evidence and scope

Production audit 48546599595, artifact 16405864593, tested merge
e69b4eaa7ce3bee6fd7788bb387194297fe11291 of pending #1728:
syntax/API 746, missing_const_for_fn 493, numeric 413, memory/work
69, resource lifetime 38, cargo exit 0. Nine expected removals,
no newly eligible positions in that tranche. Integration and REC
formatter gates found the same test-array formatting issue; exact
correction applied in a8aff50c3fb60a78168c6522b7a5f9a8e0d81d2f.
Acceptance remains pending. Branch 06F uses accepted main
f5b5a8b89eb2d8182db470ea98ca440b5564f511 and does not include pending 06E.

Read review-queue.json and deduplicated primary spans in raw
cargo.jsonl. Commerce has 52 current coordinates, including
the already classified additional decide_direct_purchase;
Storage has 54. This tranche reviews the 105 original
coordinates (51 Commerce, 54 Storage). Preserve the distinction
between compiler capability and useful compile-time API contracts.
Convert only stable fixed representation mappings, not financial
decisions, authorization, key material, runtime resource constructors,
or verified evidence. Check exact source bodies before editing.

## Selected conversions (7)

| Path (relative to crates/) | Original line | Count | Contract |
| --- | ---: | ---: | --- |
| commerce/src/domain/layers.rs | 11 | 1 | Fixed prepaid/lifetime term labels |
| commerce/src/repositories/admin_reader_audit.rs | 14 | 1 | Fixed privileged-read audit labels |
| commerce/src/repositories/direct_exposure.rs | 13 | 1 | Fixed chapter/asset grant labels |
| storage/src/repositories/admin_s3_profiles/selection.rs | 20 | 1 | Fixed select/rollback action labels |
| storage/src/repositories/free_inventory_list_s3.rs | 15 | 1 | Fixed private FREE namespace prefixes |
| storage/src/services/reconciliation.rs | 15,22 | 2 | Fixed private scope prefixes and kind labels |

Only const qualifiers change in production. Strengthen two existing
tests and add four new tests, using actual const initializers and
checking every mapped value. No change to key validation, routing,
SQL, monetary values, paid-term duration, access, audit transactions,
encryption, generation selection, deletion or reconciliation policy.
No test-module placement before production items.

## Retained (98 original coordinates)

Decisions are based on reported function signatures and API roles;
retention is not a claim that const is technically impossible.

### commerce (48)

Paths relative to crates/commerce/.

| Path | Original lines | Count | Reason |
| --- | --- | ---: | --- |
| src/domain/batch_checkout.rs | 173,184,188,196,200,204 | 6 | Live checkout command and bound financial evidence |
| src/domain/batch_volume_discount.rs | 41,45,49 | 3 | Runtime discount scope, revision and rate |
| src/domain/money.rs | 24,31,69,73,90,97 | 6 | Typed monetary and identifier construction; retain existing API without expanding const-call surface (two macro coordinates) |
| src/domain/revenue_allocation.rs | 66 | 1 | Runtime revenue policy basis points |
| src/repositories/admin_reader_audit.rs | 29 | 1 | PgPool constructor |
| src/repositories/admin_reader_entitlements.rs | 18 | 1 | Pool and live session evidence |
| src/repositories/admin_support_refunds.rs | 52 | 1 | PgPool constructor |
| src/repositories/checkout.rs | 42,52,57,63 | 4 | Pool and runtime feature configuration |
| src/repositories/creator_finance.rs | 123 | 1 | PgPool constructor |
| src/repositories/creator_payout_admin.rs | 38 | 1 | PgPool constructor |
| src/repositories/creator_payout_posting.rs | 64 | 1 | PgPool constructor |
| src/repositories/creator_wallet_credits.rs | 21 | 1 | PgPool constructor |
| src/repositories/direct_exposure.rs | 27 | 1 | PgPool constructor |
| src/repositories/direct_swaps.rs | 40 | 1 | PgPool constructor |
| src/repositories/entitlements.rs | 22 | 1 | PgPool constructor |
| src/repositories/layer_cover_cleanup.rs | 18 | 1 | PgPool constructor |
| src/repositories/layer_covers.rs | 60 | 1 | PgPool constructor |
| src/repositories/layer_entitlements.rs | 23 | 1 | PgPool constructor |
| src/repositories/layer_package_sales.rs | 31,39 | 2 | Runtime paid-term duration policy |
| src/repositories/layer_provenance.rs | 96 | 1 | PgPool constructor |
| src/repositories/layers.rs | 12 | 1 | PgPool constructor |
| src/repositories/refund_admin_review.rs | 39 | 1 | PgPool constructor |
| src/repositories/refund_approvals.rs | 68 | 1 | PgPool constructor |
| src/repositories/refund_buyer_view.rs | 27 | 1 | PgPool constructor |
| src/repositories/refund_decisions.rs | 51 | 1 | PgPool constructor |
| src/repositories/refund_preflight.rs | 55 | 1 | PgPool constructor |
| src/repositories/refund_requests.rs | 38 | 1 | PgPool constructor |
| src/repositories/swap_intent.rs | 48 | 1 | Runtime swap-intent validation policy |
| src/services/layers.rs | 20 | 1 | Runtime repository service constructor |
| tests/direct_swap_pg.rs | 121 | 1 | Runtime integration fixture |
| tests/layers_pg/layer_covers.rs | 6 | 1 | Runtime cover upload fixture |
| tests/slices_pg.rs | 314 | 1 | Runtime denial fixture |

### storage (50)

Paths relative to crates/storage/.

| Path | Original lines | Count | Reason |
| --- | --- | ---: | --- |
| src/domain/gc.rs | 51,55,63,67 | 4 | Live GC claim object/key/epoch/attempt evidence |
| src/repositories/admin_s3_profiles.rs | 36,76 | 2 | Profile revision and runtime PgPool |
| src/repositories/admin_s3_profiles/selection/free_snapshot.rs | 58,62 | 2 | Runtime review/generation evidence |
| src/repositories/encrypted_pack_catalog.rs | 24 | 1 | PgPool constructor |
| src/repositories/encrypted_pack_s3.rs | 26 | 1 | S3 client constructor |
| src/repositories/free_expected_inventory_s3.rs | 56 | 1 | S3 client constructor |
| src/repositories/free_inventory_list_s3.rs | 41 | 1 | S3 client constructor |
| src/repositories/free_pack_proof_s3.rs | 83 | 1 | S3 client constructor |
| src/repositories/free_pack_range_s3.rs | 25 | 1 | S3 client constructor |
| src/repositories/free_pack_write_s3.rs | 18 | 1 | S3 client constructor |
| src/repositories/free_quarantine_s3.rs | 46 | 1 | S3 client constructor |
| src/repositories/gc.rs | 20 | 1 | PgPool constructor |
| src/repositories/kek_rotation.rs | 21 | 1 | PgPool constructor |
| src/repositories/paid_delivery/verified_source.rs | 78 | 1 | Runtime delivery denial/error policy |
| src/repositories/reconciliation.rs | 44 | 1 | PgPool constructor |
| src/repositories/reconciliation_body.rs | 40 | 1 | PgPool constructor |
| src/repositories/reconciliation_operator.rs | 29 | 1 | PgPool constructor |
| src/repositories/reconciliation_reverse.rs | 39 | 1 | PgPool constructor |
| src/repositories/reconciliation_schedule.rs | 17,33 | 2 | Runtime schedule decision and PgPool constructor |
| src/repositories/registry.rs | 56 | 1 | PgPool constructor |
| src/services/crypto.rs | 90,147 | 2 | Runtime keyring ownership and active key selection |
| src/services/encrypted_pack.rs | 30,42,46,96,100,104,109,166,250 | 9 | Runtime verified object, pack target, member, range and digest accessors |
| src/services/free_chapter.rs | 63,67,71,75,124 | 5 | Runtime verified edition/object evidence |
| src/services/free_pack_proof.rs | 110 | 1 | Runtime verified pack proof target |
| src/services/free_pack_write.rs | 36,40 | 2 | Runtime target and placement receipt |
| src/services/free_placement.rs | 78,82,126,134 | 4 | Runtime validated placement and exact edition evidence |
| src/services/provider.rs | 40 | 1 | Runtime trusted object reference |

The additional Commerce entitlement decision
src/services/entitlements.rs:20 remains deliberately runtime,
as classified in 06C. Three newly eligible functions from earlier
tranches remain separately tracked; no double counting.

## Accounting and gates

105 original candidates reviewed; seven proposed removals,
98 retained. Original const queue through pending 06E and 06F:
362/529 classified, 46 proposed (30 accepted, 16 pending),
316 retained, 167 outstanding. Original overall syntax:
725/892 classified; 156 proposed (140 accepted, 16 pending),
569 retained, 167 outstanding. Three new candidates retained
separately. Actual accepted baseline 755 syntax/API and 502 const.
Expected standalone 748/495, combined with 06E 739/486 if
no newly eligible functions appear. Require fresh exact-head
Integration CI, repository rules and three-profile audit.
Local compiler and rustfmt unavailable. No dependencies, SQL,
schema, lint suppression, deployment or speedup claim.
