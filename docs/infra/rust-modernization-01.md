# RUST-MODERN-01 / I-02 — advisory baseline (S062)

Read-only diagnostic package, independent of production release and mandatory CI.
No product code, manifests, Cargo.lock, DB, S3, deployment or lint-gate changes.
Pin only the diagnostic compiler to 1.100.1 (the verified existing CI version).
Run on this PR and on manual dispatch after merge; no per-PR full scan by default.

## Scope and evidence

- Inventory every tracked Rust file, including tests and analyzer fixtures, with
  SHA-256, byte/line counts and path classification. Lexical matches are review
  leads only: comments, strings, macros and same-line matching can cause false
  positives/negatives. Inline tests are not separated. No automatic rewrites.
- Clippy and rust-2024-compatibility on all workspace targets in three profiles:
  defaults, exact production web feature set from tools/build_tor_production_web.sh,
  and all features (including test-only features). Linux x86_64 only; mutually
  exclusive feature/platform combinations and uncompiled files need later review.
- Keep raw Cargo JSON, stderr, versions, exit status, target inventory, unique
  diagnostics and counts by lint. Count unique primary locations within a
  profile, retain repeated emissions, never add overlapping profile counts.
  A nonzero exit, missing successful build-finished, missing workspace member
  artifacts or unknown workspace lint marks the compiler scan incomplete.
- Reuse the existing PERF-STATIC ast-grep/cargo-perf reports for SQL/S3 fan-out,
  blocking calls, async resource scopes and other structural cost candidates.
  Do not add a competing performance analyzer or treat warnings as benchmarks.

## Acceptance

Unit fixtures prove lexical locations, repeated hits, workspace filtering,
diagnostic deduplication and incomplete stream handling. CI artifacts must
identify the checked SHA; a successful scan with findings is still a valid
advisory report. No production behavior changes, so PG and browser behavior
tests are not new acceptance criteria for this diagnostic-only slice. Existing
Repository rules and integration checks remain unchanged.

## Next slices

1. Review findings by risk and domain; distinguish compatibility requirements,
   actionable improvements, intentional architecture, and false positives.
2. Pin production toolchain and edition migration separately; use cargo fix
   --edition in isolated branches/configurations, review generated diff.
3. Apply high-confidence changes by domain with full PG/S3/HTTP regression and
   representative benchmarks; keep auth, money, immutable editions, resource
   admission and dependency boundaries intact. No blanket async_trait or clone
   removal; check dyn compatibility, Send futures and borrowing first.
4. Only promote individually validated rules to CI policy. Track precise
   before/after diagnostics and measured impact, not reduced LOC alone.

## First observed baseline

PR #1638, merge snapshot 6e8297ea7ba0e3ccfc052b2f8f8c0e2c332ba6eb:
1802 tracked Rust files, 418533 lines, 9635 lexical matches. Default and
production scans completed with 21 workspace members and 301 reported targets
in each profile. Unique diagnostics: default 6403, production 7320.
Production edition compatibility: 147 tail_expr_drop_order, 52
 deprecated_safe_2024, 4 if_let_rescope, 1 impl_trait_overcaptures.
These are per-profile diagnostic locations, not confirmed defects. The
all-features scan was not yet complete when these values were recorded.

The first mandatory rules run failed because the new workflow was not in
the strict workflow inventory. Register it explicitly with a policy test;
keep the exact inventory assertion and mandatory CI unchanged.

Review queue groups: edition compatibility, resource lifetime, memory/work,
numeric review, syntax/API, other. Keep all raw diagnostics and location
metadata. Source paths may include inline tests. The queue is a triage aid,
not a reason to bulk-fix warnings or alter production contracts.

## 2026-12-09: acceptance checkpoint

Stop adding modernization categories until this checkpoint is accepted.
Initial comparison base: 8f07eac5a183967645e4f59e5979b89cea8a864c.
Edition/resource migration #1665 accepted at
dd19edb1467d694fa570e07ff94b2ffcc633cf59, exact tested tree
431597f01ec947696ffb1a7eeff7a3839eb056fe. All six workflows passed;
integration 25/25, compiler audit 4/4. Production 7391 -> 7180 diagnostics,
edition compatibility 205 -> 0, resource lifetime 57 -> 38, memory/work 333.
All-features resource 80 -> 38; all retained significant-drop sites reviewed.
Toolchain 1.100.1, Edition 2024 across 21 crates, resolver 2, serde family
1.0.230 replacing revoked 1.0.229. No deployment.

Memory checkpoint combines exact heads of #1672, #1673, #1674, #1676 and
#1677. Reviewed 81/333 original Production memory/work diagnostics, 80
proposed changes, one retained eager thread-handle collection required for
concurrent test coverage. 59 unique Rust paths; 44 nonoverlapping exact blob
copies and 15 reconciled paths. Reconstructed overlapping source deltas
against original baseline, verified Git blob SHA-1 and nonoverlapping edits;
preserved all accepted edition changes. Included exact CI rustfmt correction
for text_issues.rs from #1676. No new optimization categories, no changes
to dependencies, migrations, deployment, or repository policy.

Acceptance requires fresh integration CI, repository rules, relevant REC and
PERF-STATIC checks and three-profile audit. Compare against both original
baseline and accepted edition snapshot; check for new diagnostic classes
and intentional retained sites. Report counts as diagnostics, not errors
or performance improvements. Compare representative release-mode localhost
HTTP workloads on fixed fixtures and record throughput, latency, failures,
CPU and memory; no production traffic or load on VPS. Benchmark variation
and unexercised routes limit conclusions. Do not equate advisory scans or
faster compilation with runtime speed. Keep source PRs until combined
candidate passes. No deployment without explicit separate authorization.

### Checkpoint correction

Initial combined preflight found three rustfmt differences; applied the
exact CI formatting to book lifecycle, origin metadata and project status.
Compiler and release build failed E0433 in tor-books: hex is declared only
in dev-dependencies, not available to the library. Reverted exactly the
cover_publications.rs encoding change to the accepted main blob. The
existing object-key format, algorithm, dependency scope, and 600-line
source boundary remain intact. Defer that one optimization rather than
add a runtime dependency or expand the refactor at this checkpoint.
Of 81 reviewed sites, 79 proposed changes remain, one intentional test
collection and one deferred cover-key optimization. No new categories.
Previous comparison candidate did not compile; results for that snapshot
must not be treated as acceptance evidence for the corrected checkpoint.


## Numeric checkpoint: resolve integration-deferred positions

Combined numeric acceptance #1683 merged at
3dfcc3286aff7dceb27e0e598581b81f56c96d2a, after Edition 2024 and the
memory checkpoint #1681. All eleven source PRs and four combined
acceptance workflows succeeded; 91 paths, including 12 reconciled paths.
The original Production numeric queue (run 48298878880, artifact
16282826115) contains 931 diagnostic coordinates.

Before this slice: 417 classified, 202 prepared corrections already in
main, 192 retained with rationale, 23 deferred. Reinspect all 23 deferred
coordinates against the integrated source; all remain present.

| Deferred source path under crates/ | Original diagnostics |
| --- | ---: |
| commerce/src/repositories/layer_composition.rs | 2 |
| storage/src/repositories/encrypted_pack_s3.rs | 2 |
| storage/src/repositories/admin_s3_profiles.rs | 1 |
| storage/src/repositories/free_quarantine_s3.rs | 1 |
| storage/src/repositories/reconciliation_body.rs | 4 |
| storage/src/repositories/reconciliation_reverse.rs | 1 |
| books/src/repositories/free_s3_publish/direct_stage.rs | 9 |
| web/src/flow_exposure/worker.rs | 1 |
| web/src/free_pack_worker/activation.rs | 1 |
| web/src/free_pack_worker/runner.rs | 1 |
| Total | 23 |

D-05: checked composition counts and arithmetic; retain the 100-book cap
and subsequent membership and authorization checks. G-09: exact
nonnegative S3 length comparisons, checked credential envelope length,
quarantine size conversion and body/HEAD audit page counts. Preserve
ciphertext formats, provider request limits, lease fences, checkpoints
and skipped-row classification. S023: checked direct-stage chapter
counts, reservation indices and sizes. Preserve receipt/fingerprint
verification, transaction and immutable append semantics. Web workers:
check lease conversion before claiming; preserve heartbeat intervals.
Treat negative or impossible oversized persistence acknowledgements
as zero confirmed records rather than certifying an unobserved write.

Boundary tests cover exact and invalid encrypted PACK content lengths,
credential envelope maximum and limit+1, impossible persistence
acknowledgements, malformed stage receipts and no stage/chapter creation
on refusal. The stage fixture is a repository-only synthetic witness,
not a new claim of physical S3 verification. Existing PG/S3, checkout,
recommendation and worker integration tests remain required.

Accounting against the original queue after this draft: 417 classified,
225 prepared corrections (202 integrated, 23 in this candidate),
192 retained, zero deferred, 514 not yet reviewed. These are original
diagnostic coordinates, not proven defects or measured warning reductions.
The updated evidence document triggers the existing three-profile
advisory audit without changing workflow policy. Compare the completed
candidate audit against the original and the accepted modernization
snapshots; report newly emitted diagnostics and remaining positions.
No new dependencies, SQL, schema, public contracts, lint suppression,
merge or deployment in this slice.

## Continued memory review: direct string append

After the accepted checkpoint (#1681), continue targeted modernization.
Base 3dfcc3286aff7dceb27e0e598581b81f56c96d2a includes the subsequently
accepted numeric-safety package. The last completed memory checkpoint
Production artifact 16301969629 (audited tree
9ec9cf5ac2b7c1018bc0e767eb9b43da886d4e20) reported 69 remaining
format_push_string sites. Rechecked every site against the actual base:
61 in 24 production files, eight in six integration-test files.
Observability source has changed since that audit; reviewed all ten
current metric appends in place, preserving the newer numeric changes.

Four source commits replace exactly 69 format-then-append calls with
write! or writeln! into the existing String. Preserve every format
literal, argument, escaping step, CSRF field, route, metric name,
line ending, SQL fixture and generated import chapter. Existing access
and publication gates remain unchanged. Module-level fmt::Write imports
avoid new late-import warnings; move two existing local imports in
text_issues.rs. Keep separate I/O and formatting traits where both
are needed. All changed Rust files remain within 600 lines; no
dependency, feature, database migration or deployment changes.

Require fresh three-profile audit and full integration acceptance.
The earlier read-only public HTTP benchmark does not exercise all
these paths; do not infer global speedup or lack of local benefit
from that benchmark. Review the current diagnostic totals before
the next memory category; the previous count is not a fresh audit
of the numeric-safety merge.

## Ownership review, first tranche (06F1)

Source queue: Production audit 48374032618, artifact 16318283404,
tested merge 04c07d468e68b5aad5f2923a868f9eb8ed327b75.
After direct string append, that snapshot reports 189 memory/work rows:
85 needless_pass_by_value, 98 redundant_clone, 5 format_collect,
1 needless_collect. format_push_string is zero. Main subsequently
accepted resolver 3; review actual sources at
0e3815d4542ca1f183982288da3a34d6c14320c6.

Ownership is not copying. Prefer using an owned buffer or consuming
an owned field when that removes work; do not mechanically borrow
one-shot commands, secrets, or natural consuming adapters.

Reviewed thirteen pass-by-value sites:
- accounts recipient_dns/tests.rs respond: move the first query out of
  the owned request instead of cloning it. Preserve the remaining clone
  required to build the question/answer and all UDP fixture behavior.
- web auth.rs router_inner: move the last storage Option<Arc> into
  AuthState; all earlier clones remain where independent owners need them.
- web seo_http/chapter_page.rs indexed_head: replace only the already
  verified head tag in the owned HTML buffer. No new full-page string.
  Existing rejection rules unchanged; strengthen exact head/body test.
  The String may grow/reallocate if capacity is insufficient.
- web book_follow_page/owner_toc.rs strip_markers: reuse the owned
  buffer for absent/single markers; retain original nonoverlapping
  replacement for repeated markers and preserve the original two-pass
  ordering. Test absent, single, repeated and boundary-created markers.
- retain three books personal_books.rs row decoders: owned rows enter
  the adapter directly or through into_iter().map; no caller clone.
- retain mail launch consume_dispatch_start: ownership of the one-shot
  typed dispatch command is part of the intentional API.
- retain storage free_snapshot PreparedFreeS3Snapshot::new: keep the
  reviewed secret-bearing candidate's consuming construction boundary.
- retain owner_toc render: owned page is released after rendering,
  before composing the final HTML; borrowing does not remove a copy.
- retain three recommendations rotation tally helpers (one inline
  test, two integration-test helpers): borrowing their fixture arrays
  would not remove the clones required by the consuming shelf selector.

Four proposed corrections, nine retained decisions. No lint allowances,
public API redesign, dependency changes or deployment. Require full
regression checks and a fresh audit before counting eliminations.
The #1688 evidence document is an independent append and must be
preserved when combining the packages. No claim of global speedup.

## Ownership review, second tranche (06F2)

Source: completed Production audit of #1692, run 48381605293,
artifact 16325101393 (merge 80b0e61f97f7fd497beb7eb5ea6c43574bb1afcc).
It confirms four earlier needless_pass_by_value removals (85 -> 81).
Main for this independently reviewable package remains
0e3815d4542ca1f183982288da3a34d6c14320c6.
The #1688 and #1692 source changes are disjoint from this package;
their evidence document append sections must all be preserved.

Twenty additional ownership diagnostics reviewed, seven corrections:
- header_nav.rs render: consume the existing HTML String. Replace
  each of the four navigation markers in the original sequential order,
  reusing the buffer for zero or one occurrence and preserving standard
  String::replace semantics for repeated occurrences. All existing
  authorization, dialog, CSRF, SRI and markup decisions are unchanged.
  Regression test compares absent, single and repeated marker behavior
  including Unicode and replacements containing the marker itself.
  String growth may reallocate, and byte movement still has a cost.
- drop_u_current_encrypted.rs decrypt_wire and decrypt_current:
  serialize typed payloads directly into the existing child stdin.
  Remove intermediate JSON trees and the explicit content clone.
  Move formerly consumed grants into payloads; do not extend their
  lifetime across subsequent awaits. Preserve expected chapter/version
  string encodings, text, origin, and the original JS assertions.
- drop_u_encrypted_assets.rs decrypt_png: serialize the borrowed typed
  content with the same PNG witness, without first building a Value.
- opening_retains_purchase.rs verify_signed_plaintext: move both grants
  into the serialized payload. Keep their order, scope and exact
  plaintext/ciphertext verification.
- fixture_writer.rs save_ephemeral_fixture (grant, expiry_probe_url):
  move the two owned Values and the owned Layer grant into the JSON
  object. Preserve its fields and values, private create-new mode 0600,
  temp directory restriction, and sync. JSON member order is not a
  contract of the browser fixtures.

Thirteen intentional retained sites:
- nine consuming SQL error adapters in books repositories:
  free_key_quarantine::sql_error, free_pack_activation::map_error,
  free_pack_attach::write_error, free_pack_cutover::db_error,
  free_pack_rollback::write_error, free_s3_publish::write_error,
  paid_assets::write_error, paid_storage::map_write, and
  postgres/chapter_published_edit::write_error. Actual map_err call
  sites consume the error and do not clone it. Preserve all SQLSTATE
  mappings rather than introduce wrapper closures for a lint count.
- free_s3_publish/batch.rs require_batch_count: caller-owned, small
  query result is not cloned. Keep the row-count conflict guard.
- public_catalog.rs CatalogPageQuery and reader_private.rs
  PrivateReaderOptions: preserve established presentation API and
  short-lived option bundles; no unnecessary clone found.
- free_author_s3_pg.rs browser: consumes a temporary fixture config
  before returning; all callers construct a fresh JSON value. Borrowing
  alone does not remove a copy or serialization.

Cumulative review: 33/85 original ownership sites, 11 proposed
corrections and 22 intentional retained decisions. Four earlier
removals are confirmed; seven new corrections still need CI/audit.
No public API redesign, dependency changes, lint suppression, database
migrations or deployment. Changed production file within 600 lines
and test files within 1000 lines. Benchmark effect not established.

## Ownership review, third tranche (06F3)

All four workflows passed for each independent package #1688, #1692,
and #1694, including integration 25/25 and audit 4/4. Production
#1694 artifact 16325438277 (run 48384547508, merge
3117860a9924e4753ff4f9d6bfd12e00ed652cfa) reports 78
needless_pass_by_value rows, versus 85 at its main base. #1692
independently reports 81. A combined audit remains necessary.
The latest main advanced during review to
afac823200077f792e20c0cc839add1f581194c0; only the Rust configuration
architecture test changed since 0e3815d4. Verified all six source
blobs before editing.

Thirty additional original Production sites reviewed. Six changes:
- Add PgCatalog::into_pool to transfer its existing bounded pool.
  Preserve the existing borrowed pool API and all constructor signatures.
  Use the consuming operation at both import worker starts, cover CDN
  lifecycle start, CoverRunner::new and PgPaidAuthorAssets::new.
  Five sites avoid a redundant pool handle clone/drop at initialization.
  The borrowed ChapterImportWorker::new still clones exactly one
  catalogue handle as before (PgCatalog contains only that pool).
  No new pool, connection, timeout, dependency or direct SQLx use in web.
  No worker scheduling, lease, authorization or credential changes.
- chapter_order/group_form.rs review consumes its owned preview rows
  before final rendering. Encode the exact numeric POST plan directly
  into one String rather than allocating per-row strings and a vector.
  Preserve order, separators, revision, command, CSRF, all validation
  and form text; extend decode/encode assertions for zero/one/two rows.

Twenty-four retained sites, with rationale:
- books services: normalize_discovery_fields, new_book_with_taxonomy,
  save_chapter, with_registration_metadata (four borrowed-field
  request bundles; no deep copy; keep existing public API).
- tests: free_expected_inventory_pg/retention_race assert_lock_unavailable,
  free_inventory_cycles_pg/pack_placement_gate assert_sqlstate,
  collection_retirement_installed_upgrade_pg/proofs code,
  rec_preferences_installed_upgrade_pg assert_legacy_fence (four
  consuming final SQL error assertions, no caller clones).
- recommendations exposure/write hourly_write_error (owned map_err
  adapter preserves the important contention vs unavailable distinction).
- web auth: honeypot record (fieldless enum); mail_pages conversation,
  moderation_confirm confirmation_page, moderation_covers queue_body,
  moderation_deletion_queue_render render, moderation_registration
  queue_body, author_chapter_pages/book_workspace
  detail_with_covers_with_demand_page (six presentation bundles);
  moderation_books error_code, moderation_covers error_code,
  moderation_registration error_code (three terminal error mappings).
  No owned buffer to reuse or unnecessary deep copy established.
- storage crypto asset open_registered_asset, open
  open_registered_paid_chapter (two borrowed-field envelope bundles;
  preserve zeroization, size checks and authentication boundary).
- books postgres/book_guest_reading decode and reading
  free_s3_ref/current_encrypted decode (two terminal owned SQL rows
  consumed directly by option map/decode, no clone).
- web observability endpoint (owned HeaderMap from extractor; no clone,
  immediate response boundary; separate #1688 changes metric formatting).

Cumulative original ownership review: 63/85, seventeen proposed
corrections (eleven independently confirmed by earlier audits), 46
retained. Do not equate warning counts with byte copies. Five pool
optimizations are startup-only; group encoding is on the form path.
All six Rust files <=600 lines. No lint allowance, policy/migration/
manifest change or deployment. One additive ownership-transfer API;
existing callers remain compatible. Full CI and three-profile audit
required. Preserve all earlier evidence sections on integration.

## Ownership review, final tranche (06F4)

Original Production queue: #1688 run 48374032618, artifact 16318283404.
Read the raw Cargo JSON diagnostics, deduplicated primary locations
(path, line, column): 85 original needless_pass_by_value sites.
Cross-reference the 63 individual decisions in 06F1-F3; review the
remaining 22 against actual source at main
9baca61d6fd28b123ca81ed99b813bd6efa78b35, which already contains
the accepted numeric checkpoint #1685, consolidated memory #1688
and ownership #1695. The latter's independent Production audit
(run 48394701397, artifact 16331815018) reports 79 ownership rows
(85 -> 79 in isolation); do not add independent reductions as a
substitute for a fresh combined scan.

All 22 remaining sites are intentional consuming SQL adapters.
Twelve terminal row decoders, called with owned query results,
Option::map, into_iter().map or equivalent consuming closures:
- reading repositories/free_s3_ref.rs decode: SHA-256 and size
  validation; five owned optional-row maps.
- reading repositories/postgres/toc_window.rs chapter_from_row:
  owned anchor row after extracting key/revision and owned window rows.
- reading repositories/sync.rs parse_receipt: owned optional row or
  terminal use of the stored progress row.
- search repositories/showcases.rs decode_book: owned result rows,
  checked ID and owned search metadata.
- books repositories/translation_team_books.rs decode_book and
  translation_teams.rs decode: owned result rows in team queries.
- books repositories/postgres.rs decode_public and shadow.rs decode:
  owned optional/list rows, preserve public visibility and checked IDs.
- commerce repositories/entitlements/toc_window.rs chapter_from_row:
  owned window rows, preserve purchased/version access distinction.
- social repositories/book_collections.rs row_collection: owned
  create, list and detail rows.
- mail repositories/launch.rs decode: owned optional snapshot row,
  preserve sealed profile validity, limits and usage checks.
- referrals repositories/postgres.rs ReferralCandidate::from_row:
  owned optional rows for both manual and guest capture provenance.

Ten terminal error adapters, consuming the original error without a clone:
- books repositories/translation_team_books.rs db_error,
  translation_team_invites.rs db_error, translation_teams.rs db_error:
  preserve 23505 -> Conflict, other errors -> Unavailable.
- commerce repositories/checkout.rs unavailable and
  checkout/batch.rs unavailable: preserve P0R38 -> InsufficientBalance,
  other errors -> Unavailable, existing transaction/replay behavior.
- social repositories/book_rooms.rs missing_or_unavailable,
  group_mail.rs missing_or_unavailable, mail.rs foreign_or_unavailable:
  preserve 23503 -> NotFound, other errors -> Unavailable.
- storage repositories/encrypted_pack_catalog.rs map_error:
  preserve 23505/23514/23503 -> Conflict.
- storage repositories/registry.rs sql_error:
  preserve 23505 -> Conflict, 23514 -> Invalid and fallback Unavailable.

Moving an owned PgRow or sqlx::Error into a function is not cloning its
heap data. Replacing these signatures with references would mostly
introduce closures/borrowing at call sites, and can prolong the source
row lifetime. No eliminated allocation or deep copy is established.
No source rewrite or lint suppression is warranted for these 22 sites.
Keep the existing contracts, row validation and error mapping.

Original ownership review complete: 85/85 classified, 17 proposed
corrections now included in main, 68 intentional retained sites.
This tranche: 22 reviewed, zero code changes. Original memory/work
review accounting: 235/333 classified; 98 original redundant_clone
sites remain. This is classification progress, not the current
diagnostic count or a benchmark. Prior deferred cover-key optimization
and remaining diagnostic occurrences must stay visible; do not claim
zero memory/work warnings. Fresh three-profile audit on the combined
main-based tree is required to establish actual counts. No runtime
gain claimed, no policy, dependency, migration, source or deployment
change in this documentation-only checkpoint.

## Redundant clone review, first tranche (06G1)

#1696 passed integration 25/25, compiler audit 4/4 and repository
rules. Its Production artifact 16337246173 from run 48407848639
(tested merge cac8139816cbcf0adee09da06e59e844f16552e1) confirms:
6696 total diagnostics, 172 memory/work; needless_pass_by_value
85 -> 68 across the combined changes, exactly 17 eliminations.
Remaining: 98 redundant_clone, 5 format_collect, 1 needless_collect,
and 68 intentionally retained ownership sites. All 21 workspace
members and 301 reported targets; complete advisory scan.

Review the 27 unique original redundant_clone locations outside
crates/web/tests, across 17 Rust paths. This branch is stacked on
the green documentation-only #1696 head f1a70a3b; main remains
9baca61d. Recheck each target line and base blob SHA. Remove exactly
27 diagnosed clone calls, including 13 production sites and 14
test/example sites. Do not remove clones outside the audit queue.

- books zip_import.rs: move the normalized filename into the duplicate
  detection set after the suffix checks. Avoid one owned String copy
  per admitted member, preserve original filename, case-insensitive
  collision rejection, extension checks, traversal and size bounds.
  Add explicit case-insensitive collision test with distinct chapter
  numbers to distinguish the filename and chapter-number checks.
- web auth.rs: move the final owned pool into notification preferences.
  editorial_http/display.rs, guest_prefix_worker/consumer.rs (2),
  free_pack_worker/inventory_dry_run.rs (2), inventory_operator.rs,
  public_reader_http.rs, drop_pack_bootstrap.rs (3),
  paid_author_bootstrap/runtime.rs: remove second handle clone from
  catalog.pool(), which already returns an owned PgPool. Keep the
  same pool and connections, all schema probes, authorization and
  bucket checks. Public reader discussion path benefits per call;
  other production handle changes mainly concern setup.
- web auth/reset_queue/support_reply/tests.rs (3), examples
  drop_quarantine.rs and drop_pack_rollback_drill.rs: remove the
  same redundant handle clone. Preserve all test/drill boundaries.
- books chapter_file_import.rs, observability trace_store_daemon.rs,
  mail services/launch/tests.rs (2), storage free_pack_proof.rs (4),
  web pages/library/update/tests.rs: move existing owned final-use
  fixtures (chapter vector, socket path, snapshots, sidecar, editions,
  targets and page). Keep independent clones needed by earlier or
  repeated checks. Preserve all assertion inputs and expected results.

No new crate, API, policy, schema, permissions or deployment changes.
All changed Rust files remain at most 600 lines. Local compiler and
rustfmt unavailable; require full integration, formatting, repository
rules and fresh three-profile audit. No benchmark or global speed
claim; pool clone is primarily a reference count operation, not a
copy of a database connection. Cumulative original review accounting:
262/333 classified, 27/98 redundant_clone proposed eliminations;
71 remaining in web integration-test files. Reconcile residual
format_collect and needless_collect occurrences before closing
memory/work. The original classification denominator is not a
current lint count.

## Redundant clone review, final tranche (06G2)

Source: completed Production advisory run 48411536814, artifact
16338437587, tested merge b2554d88bdd4cf0c074cd7a6bec62d02b653403c.
Complete scan, cargo exit 0, 21 workspace members, 301 targets.
The combined #1697 tree confirms redundant_clone 98 -> 71 and
needless_pass_by_value remains 68. Memory/work 172 -> 146:
27 removals and one additional format_push_string occurrence on
the advanced main. Total diagnostics 6685. #1697 repository rules,
PERF-STATIC and advisory audit are green; integration is not yet
fully accepted at the start of this tranche.

Read raw Cargo JSON and deduplicate all remaining redundant_clone
primary coordinates. All 71 unique suggestions are machine-applicable
deletions of .clone() after catalog.pool(), f.catalog.pool(), or
self.catalog.pool(). Verify each diagnostic's actual source line
against #1697 head c1533528d7a8a84cce21c3aae833147f823b7a76.
PgCatalog::pool returns an owned PgPool handle, not a reference.
Remove exactly the 71 second clones across 32 integration test
files under crates/web/tests; no unrelated edits or line additions.
Preserve existing pool ownership at every constructor, connections,
DB isolation, test fixtures, SQL, assertions, access policy, crypto,
browser and S3 verification. Existing test line counts unchanged
(maximum 840, below the 1000-line integration test boundary).

Original memory/work review: 333/333 classified, redundant_clone
98/98 proposed eliminations (27 independently confirmed, 71 pending
fresh audit). Do not claim that all current memory/work warnings
are gone. On the prior audited tree 68 intentional ownership,
5 format_collect, 1 needless_collect and 1 format_push_string
remain in addition to the 71 clones. Reconcile residual and newly
introduced occurrences before accepting the memory/work checkpoint.
This tranche changes test code only and does not directly accelerate
production. No dependencies, policies, schemas or deployment changed.
Run full integration CI and the three-profile advisory audit on the
combined 06F4/06G1/06G2 tree. Preserve source ancestry; accept the
combined PR only after checks succeed. No local compiler/rustfmt
available, no performance claim without measured benchmarks.

## Memory/work residual reconciliation (06H)

Production advisory run 48414666772, artifact 16340117463, checked
merge 96e9bfbab4ef3ad23ed46c87904b7c9791ec5a47: cargo exit 0,
complete scan, 21 workspace members and 301 reported targets.
Total unique diagnostics 6614, memory/work 75 (333 originally).
Redundant_clone is absent: all 98 original removals now independently
confirmed. Remaining memory/work: 68 intentional needless_pass_by_value,
five format_collect, one format_push_string and one needless_collect.
The first #1699 integration and REC runs failed preflight rustfmt
(four hunks in three integration-test files); no functional acceptance
from those runs. Updated #1699 head 8dc6a829 already includes the
format corrections, #1269 recommendation regressions and accepted
main c8894ffd with AAD/session/body regression changes intact.
The new combined CI was still queued/in progress when this review began.

Recheck the seven unique residual diagnostic coordinates against that
exact updated head:
- books cover_publications.rs: format lowercase SHA-256 directly
  into the final object-key String, retaining the exact immutable
  key namespace and CDN wildcard purge path. Reserve 69 trailing
  bytes (64 digest digits and five suffix bytes). No new dependency;
  the former hex-crate implementation could not compile as a library.
  Move the existing test into the conventional child tests.rs module
  to stay within the 600-line production limit, and extend its exact
  key and purge assertions to cover leading zeros and 0xff.
- web moderation_book_history.rs: both constant filter option
  lists write directly into a String, with a shared private helper.
  Preserve labels, order, selected markers, all page escaping and
  moderator-only access. Extend exact selected/default assertions.
- web author_pages.rs: write team options directly into the
  existing buffer, preserving escaped team names and all form fields.
- web reader_guest.rs: append paragraph wrappers and escaped text
  directly, retaining newline-to-br conversion, blank filtering,
  empty fallback and preview-only/noindex behavior. Add a combined
  newline, empty-paragraph and escaping regression assertion.
- web paid_grants_http/paid_source.rs: write the expected numeric
  version attribute directly into the existing replacement buffer.
  Preserve the literal shell marker count, disabled path, version
  binding, authentication, and all verified-source checks.
- observability sqlite/background.rs: intentionally retain the
  eager collection of 32 thread handles before joining. Applying
  Clippy's lazy iterator suggestion would serialize spawn and join
  and change the concurrency witness. No allowance or code change.

Six proposed string-work removals in five existing Rust files plus
one relocated test module; one residual diagnostic intentionally
retained. If confirmed by a fresh combined audit with no new
occurrences, memory/work becomes 69 (68 ownership, one concurrency
test). This is a forecast, not an accepted count. Source sizes at
most 585 lines. No dependency, schema, policy or deployment change.
Keep prior candidates open until the combined gate passes; no
local compiler/rustfmt available, require Integration CI, REC,
repository rules, PERF-STATIC and three-profile audit. No runtime
gain claimed before representative measurements.

## Final numeric, memory and resource reconciliation (07A)

Accepted #1698, main 5aca9ad8541b4bd38d31e134456ba1e45068da8e,
with the exact CI-tested tree 2f7b4ef01f84e640c444d0817e9360e675ab25a4.
Integration 25/25, five workflows successful. Production advisory run
48434343230, artifact 16349416127, 21 workspace members, 301 targets,
cargo exit 0. Numeric-review 415, memory-and-work 69, resource-lifetime
38, syntax-and-api 892. Default/all-features numeric 308/415, memory
66/70, resource 33/38. All three profiles complete; no runtime claim.

Original numeric queue 931 classified, 518 corrections accepted,
413 retained. Two additional cast_sign_loss diagnostics occur in
Layer integration test files encrypted_source.rs:125 and
its child encrypted_source/illustrated.rs:41. Both convert a signed
PostgreSQL fixture book ID to u64. Use checked conversion with a
fixture-specific failure message; valid IDs and all assertions,
SQL, encryption and archive access behavior remain unchanged.
Expected production numeric count 413, subject to fresh audit.

All 38 current resource-lifetime coordinates are significant_drop_tightening.
Reconcile the current production review queue with the 04C review:
19 terminal/appropriately scoped releases, six protected operations,
13 ownership transfers/consuming cleanup calls. Paths and occurrence
counts match the retained 04C set, with line shifts only. Retain the
38 warnings, including storage receipt reconciliation and exposure
fixture cleanup. No mechanically inserted drop calls or lint allows.
The two earlier actionable test-store sites are absent. Resource
review is complete for this snapshot, not an assertion that all future
lock lifetimes are safe. Memory 69: 68 reviewed ownership sites and
one deliberate concurrent test collection. No policy, schema,
dependency, runtime code or deployment changes in this follow-up.
Require exact candidate full CI and all three advisory profiles.

## Syntax/API review: small categories (RUST-SYNTAX-01)

Accepted #1711 main dd457f2df08b985c984a1ec8ae56a9075cf16e41.
Production audit 48438665682, artifact 16350499963, exact tested tree
6c4d70452330855178df4df899a86d5dc03fdefb: numeric 413 (931 initially),
memory/work 69, resource lifetime 38, syntax/API 892. All three profiles
and inventory successful. Begin syntax review with the nine coordinates
from three smallest categories. Raw cargo.jsonl contains seven diagnostic
messages: one lifetime message has three primary spans. Preserve the
baseline queue's coordinate accounting, not message count.

| Category | Baseline coordinates | Proposed corrections | Retained |
| --- | ---: | ---: | ---: |
| collapsible_else_if | 1 | 1 | 0 |
| elidable_lifetime_names | 3 | 3 | 0 |
| manual_is_variant_and | 5 | 5 | 0 |
| Total | 9 | 9 | 0 |

- Web main.rs: flatten the final unauthenticated PostgreSQL router branch;
  the same cover-store match and router calls remain in the same order.
- Recommendations exposure/report.rs: elide a single input/output borrow
  lifetime; SQLx query still borrows the sole ExposureFilter reference.
  Preserve SQL, bound values, query result and exposure access rules.
- Reading progress.rs: check Result directly instead of Option/filter;
  keep positive inclusive block-index bounds and conversion failure denial.
- Web admin_mail_cost/profile.rs and admin_s3.rs: use Result::is_ok_and;
  keep the exact HTTP localhost/127.0.0.1 predicate, secure-cookie branch,
  step-up, authorization and existing URI parsing. Invalid URI still denies
  the loopback exception. Do not broaden to IPv6 or change parsing rules.
- Web yandex_cdn_purge.rs: require both parsed u64 IDs to be nonzero using
  Result::is_ok_and; retain path, digest, variant and wildcard restrictions.
  Add zero, negative, overflow, malformed and maximum-ID tests. Extend
  reader bounds and S3 origin tests, retain all existing assertions.

All six Rust files remain within 600 lines; no dependencies, SQL, schema,
contract, lint allowances or deployment changes. Expected 883 remaining
original syntax/API coordinates if fresh audit confirms the nine removals.
Local compilation/rustfmt not checked; exact full CI and three profiles
required before acceptance. No measured performance improvement claimed.

## Syntax/API review: Option and Result branches (RUST-SYNTAX-02)

Baseline: Production audit 48438665682, artifact 16350499963, accepted
main dd457f2df08b985c984a1ec8ae56a9075cf16e41. Review all 60 original
`option_if_let_else` coordinates (46 Web, 14 other crates). Clippy marks
these suggestions MaybeIncorrect; do not apply them mechanically.

Five proposed corrections: use map_or with the existing canonical-order
function and constant overflow fallback; unwrap_or for the operator-test
timeout outcome; ok_or for the ranking session's absent-user case; map_or
with the existing constructors for resolved registration and support
sources. Keep all awaits, guard lifetimes, error outcomes and source
validation. Add exact append-ceiling tests for zero, i32::MAX - 1 and
i32::MAX. No new eager expensive work, policy or public API change.

| Domain | Reviewed | Proposed | Retained |
| --- | ---: | ---: | ---: |
| Accounts | 2 | 0 | 2 |
| Books | 4 | 1 | 3 |
| Commerce | 2 | 0 | 2 |
| Discussions | 1 | 0 | 1 |
| Mail | 2 | 1 | 1 |
| Reading | 1 | 0 | 1 |
| Search | 2 | 0 | 2 |
| Web | 46 | 3 | 43 |
| Total | 60 | 5 | 55 |

Retained positions below use original artifact paths (relative to crates/)
and coordinates. Preserve explicit branching for policy, distinct states,
lazy side effects, templates or test readability; no lint suppression.

| File and original lines | Retained | Reason |
| --- | ---: | --- |
| accounts/src/services/login_identity.rs:42 | 1 | Explicit authentication digest namespaces |
| accounts/src/services/validation.rs:47 | 1 | Random fallback generated only when absent |
| books/src/repositories/guest_prefix/scheduler.rs:101 | 1 | Explicit scheduler cursor states |
| books/src/repositories/postgres/book_creation.rs:121 | 1 | Digest ownership and conditional transform |
| books/tests/book_slot_occurrences_pg.rs:113 | 1 | Winner/loser test and lazy unwrap |
| commerce/src/repositories/admin_reader_entitlements.rs:274,317 | 2 | Explicit allowed and denied outcomes |
| discussions/src/domain/spoilers.rs:54 | 1 | Two distinct parser branches |
| mail/src/domain/quota/identity/mod.rs:173 | 1 | Distinct IPv4/IPv6 digest namespaces |
| reading/src/repositories/notification_preferences.rs:35 | 1 | Missing row versus invalid stored preference |
| search/src/services/seo.rs:33,57 | 2 | Explicit SEO gate and invalid-identity denial |
| web/src/auth/account_form_http.rs:477 | 1 | Password verification versus dummy work |
| web/src/auth/admin_mail_cost/profile.rs:78 | 1 | Distinct profile-display states |
| web/src/auth/audience_http/render/group_returns.rs:169 | 1 | Explicit filter URL alternatives |
| web/src/auth/audience_http/render/groups.rs:252 | 1 | Explicit filter URL alternatives |
| web/src/auth/auth_observation.rs:64 | 1 | Paired source/subnet values |
| web/src/auth/batch_checkout_browser.rs:412 | 1 | Stale-offer denial versus confirmation |
| web/src/auth/book_access_level.rs:29,36 | 2 | Age-policy branches and form construction |
| web/src/auth/book_comments.rs:132,181,320 | 3 | Overflow fallback, authenticated form/token, canonical payload |
| web/src/auth/book_ownership_finance.rs:81 | 1 | Explicit financial form availability |
| web/src/auth/book_stats_http.rs:113 | 1 | Cursor URL readability |
| web/src/auth/chapter_comments.rs:64 | 1 | Canonical comment scope payload |
| web/src/auth/layer_routes/layer_books/grid.rs:65 | 1 | Ordered cover fallbacks |
| web/src/auth/postbox_feedback.rs:74 | 1 | Explicit missing-config logging |
| web/src/auth/referral_alias.rs:77 | 1 | Explicit status and failure mapping |
| web/src/auth/support_bundle/../support_identity.rs:66 | 1 | Distinct privacy-preserving identity namespaces |
| web/src/auth_cookies.rs:134 | 1 | Explicit missing-Origin policy and CSRF comment |
| web/src/author_chapter_pages.rs:422 | 1 | Nested schedule status/template |
| web/src/book_follow_page.rs:160 | 1 | Paired paid-prefix and editability policy |
| web/src/operator_overview.rs:132,140,148,177,195 | 5 | Distinct measured/unmeasured templates |
| web/src/pages.rs:307 | 1 | Ordered reader action choices |
| web/src/pages/layer_storefront.rs:31,227 | 2 | Cover priority and term display |
| web/src/pages/library.rs:298 | 1 | Explicit purchase/access/checkout states |
| web/src/pages/profile_settings.rs:22 | 1 | Separate immutable-handle and form templates |
| web/src/pages/reader_free_comments.rs:27 | 1 | Distinct comment/reply form fields |
| web/src/pages/reader_paid.rs:166 | 1 | Active versus locked navigation markup |
| web/src/paid_grants_http/paid_comments.rs:223 | 1 | Canonical comment scope payload |
| web/src/seo_http.rs:124,152,175 | 3 | Explicit HTTP success/failure responses |
| web/tests/book_follow_http_pg.rs:146 | 1 | Fixture URL readability |
| web/tests/drop_04a_pack_direct_pg_minio/layer_archive.rs:126 | 1 | Fixture cookie alternatives |
| web/tests/layer_checkout_http_pg.rs:70 | 1 | Fixture cookie alternatives |
| web/tests/layer_free_private_s3_pg.rs:111 | 1 | Fixture cookie alternatives |
| web/tests/paid_grants_s3_pg/drop_u_server_source.rs:167 | 1 | Distinct fixture SQL conditions |
| web/tests/paid_grants_s3_pg/opening_retains_purchase.rs:599 | 1 | Explicit fixture add/drop constraint SQL |

Total original syntax/API review: 69/892 classified across packages 01
and 02, 14 proposed removals and 55 intentionally retained. Package 01
has independent pending CI; counts are planned, not compiler-confirmed.
Run full integration and three advisory profiles before acceptance.

## Syntax/API review: map and fallback chains (RUST-SYNTAX-03)

Accepted Syntax-01 main 7abf2f70fd5eccce4471480f8b882b97f4c0d014;
Production audit 48445263834, artifact 16354406272, tested merge
a00f816081cb45e0282453cc6331ab369ba54150: 883 syntax/API, 413 numeric,
69 memory/work, 38 resource-lifetime. Original map_unwrap_or queue: 77
unique primary coordinates in 53 files. Inspected deduplicated primary
expression spans and MachineApplicable suggestions from raw cargo.jsonl.
The selected expressions were matched uniquely in current-main sources
before applying edits. Retained decisions below concern the observed
expressions, not a new whole-file security or lifetime audit.

| Form | Reviewed | Proposed | Retained |
| --- | ---: | ---: | ---: |
| map + unwrap_or | 13 | 13 | 0 |
| map + unwrap_or_else | 22 | 8 | 14 |
| map + unwrap_or_default | 42 | 0 | 42 |
| Total | 77 | 21 | 56 |

Use map_or only with inert literal or enum/tuple defaults (empty string,
zero, default fixture port, Unknown and Long). Preserve parsing panics
for malformed disposable database ports, exact route registry indices,
unknown-route fallback, saturating time arithmetic, SQL source IDs,
CSRF empty-string behavior, CDN content-length parsing, and RIL fixture
assertions. Use map_or_else for the unknown route constructor and seven
simple numeric-to-string/absent-label cases; allocating fallback strings
must still occur only on None. No changes to data values, access checks,
SQL, route tables, dependencies, tests' expected outcomes or schemas.
Eighteen changed Rust files. No lint allowances or runtime speed claim.

For the 42 default-form expressions, retain the established, explicit
map/unwrap_or_default idiom; it communicates the fallback and preserves
existing default construction and compatibility. Do not introduce a
new convenience API solely for the warning count. Original coordinates
(relative to crates/) from artifact 16354406272:

| File | Lines | Count |
| --- | --- | ---: |
| books/src/services/book_registration.rs | 192 | 1 |
| discussions/src/services/inbox.rs | 85 | 1 |
| web/src/auth/admin_mail_cost/view.rs | 103,108,111,114 | 4 |
| web/src/auth/audience_http/render/canonical.rs | 31 | 1 |
| web/src/auth/audience_http/render/canonical/ranking.rs | 36 | 1 |
| web/src/auth/batch_checkout_browser.rs | 396 | 1 |
| web/src/auth/book_origin_metadata.rs | 50 | 1 |
| web/src/auth/direct_swap_browser.rs | 183,225 | 2 |
| web/src/auth/group_mail.rs | 239,243 | 2 |
| web/src/auth/mail.rs | 254,255 | 2 |
| web/src/auth/moderation_overdue_inbox.rs | 72 | 1 |
| web/src/auth/teams/analytics.rs | 214 | 1 |
| web/src/book_error_pages.rs | 77 | 1 |
| web/src/editorial_http/display.rs | 182,215 | 2 |
| web/src/flow_exposure/mod.rs | 179 | 1 |
| web/src/flow_exposure/render.rs | 241 | 1 |
| web/src/header_nav.rs | 292 | 1 |
| web/src/lib.rs | 550 | 1 |
| web/src/observability.rs | 215 | 1 |
| web/src/pages/account.rs | 49,91,362 | 3 |
| web/src/pages/library.rs | 127,365 | 2 |
| web/src/pages/library_saved_free.rs | 65 | 1 |
| web/src/pages/password_reset.rs | 26 | 1 |
| web/src/pages/profile_settings.rs | 19 | 1 |
| web/src/pages/public_catalog.rs | 317 | 1 |
| web/src/pages/reader_free.rs | 141,168,184 | 3 |
| web/src/pages/reader_private.rs | 208,212 | 2 |
| web/src/pages/referrals.rs | 36 | 1 |
| web/src/recommendation_http/pages.rs | 85 | 1 |

The 14 other lazy cases remain explicit for readability and to avoid
reordering more complicated formatting/ownership operations for no
established benefit:

| File | Lines | Reason |
| --- | --- | --- |
| web/src/auth/audience_http/render/seo.rs | 26,95 | Keep decimal-position rendering and fallback visibly separate, including the long write macro. |
| web/src/auth/audience_http/signals/render.rs | 151 | Keep percent formatting and unknown label separate. |
| web/src/auth/collections.rs | 341 | Keep rating display and absent-rating message separate. |
| web/src/auth/layer_routes/layer_books/grid.rs | 73 | Retain clear cover-versus-placeholder markup. |
| web/src/auth/referral_dashboard.rs | 146 | Retain explicit URL mapping and redirect fallback after validated BookUrl. |
| web/src/flow_signal_worker/providers.rs | 94 | Retain existing timestamp clone/mapping and label fallback; no ownership refactor. |
| web/src/operator_overview.rs | 116,121,126,180,198,215 | Keep measured versus unmeasured formatting, including longer HTML closures, readable. |
| web/src/operator_overview/workers.rs | 83 | Keep saturating elapsed-time formatting separate from missing measurement. |

Cumulative original Syntax/API queue across 01/02/03: 146/892 classified,
35 proposed removals (9 accepted; 26 pending), 111 retained. This tranche
is based on accepted 01, not the still-pending 02; preserve both evidence
appends during later integration. Expected standalone syntax count 862,
and 857 after accepting 02 as well, subject to fresh compiler evidence.
Local compiler/rustfmt unavailable. Require full integration CI,
repository rules, relevant advisory checks and all three audit profiles.
No deployment.

## Syntax/API: direct method references (RUST-SYNTAX-04)

See [method-reference review](rust-syntax-04.md) for all 79 original
coordinates: 13 proposed removals and 66 intentional adapters.
Standalone expected syntax/API 870; fresh audit required.

## Syntax/API review: explicit failure guards (RUST-SYNTAX-05A)

Accepted Syntax-01 main 7abf2f70fd5eccce4471480f8b882b97f4c0d014;
Production audit 48445263834, artifact 16354406272, tested merge
a00f816081cb45e0282453cc6331ab369ba54150. Deduplicated raw Cargo
manual_let_else primary coordinates: 138 in 85 files, Web 129,
Discussions 4, Books 2, Storage 2, Mail 1. Review the actual match
expressions, not only lint names. Do not apply HasPlaceholders suggestions
mechanically. Keep this tranche bounded to synchronous validation.

| Decision | Coordinates |
| --- | ---: |
| Proposed let-else conversion | 44 |
| Retained after expression review | 73 |
| Deferred for next tranche | 21 |
| Total | 138 |

44 uniquely matched original expressions in 31 existing Web Rust files
are changed to let-else with the same successful binding, scrutinee,
error status and immediate return. Form/Query destructuring, bounded
price/ID/cursor parsing, canonical registration request, paid/free
comment validation, checkout input and layer/filter checks are unchanged.
No await, transaction, new resource, query, retry, permission decision,
SQL, schema, dependency, assertion, or error variant is changed. Preserve
all clones and ownership transfers, HTTP error and secure response helpers.
Do not treat syntax cleanup as measured runtime improvement. Existing full
CI and three compiler profiles required; local compiler/rustfmt unavailable.

Retain the following original coordinates (paths relative to crates/).
These are explicit scope/readability decisions, not assertions that
let-else is impossible or that a defect has been established:

| Group | Coordinates | Reason |
| --- | --- | --- |
| Transaction/reconciliation (8) | books/src/repositories/postgres/book_delayed_schedule/frontier.rs:218; books/src/repositories/postgres/book_delayed_schedule/release.rs:114; discussions/src/repositories/paid_chapter_comments.rs:78; discussions/src/repositories/public_book_comments.rs:158,417; discussions/src/repositories/public_chapter_comments.rs:120; storage/src/repositories/reconciliation_body.rs:191; storage/src/repositories/reconciliation_reverse.rs:189 | Retain explicit transaction begin, rollback and error-evidence recording. No release-order or reconciliation change justified. |
| Symmetric fixture alternatives (2) | mail/tests/quota_pg/postbox_profile/operator_test.rs:92; web/tests/scheduled_release_http_pg/seo_chapter_checkpoint.rs:49 | Keep symmetric success/conflict and exactly-one-worker match witnesses; do not make test patterns less clear. |
| Resource acquisition (4) | web/src/auth/notification_proof_delivery.rs:65; web/src/auth/reset_delivery.rs:59; web/src/free_pack_http.rs:319; web/src/free_pack_http/layer_archive.rs:136 | Preserve child process and semaphore permit acquisition/drop scopes. |
| Explicit branches (4) | web/src/auth/account_form_http.rs:296,445; web/src/auth/audience_http/returns.rs:41; web/src/recommendation_http/decorate.rs:150 | Keep invite error rendering, invalid-auth observation, allowed-days match and original response fallback on invalid UTF-8 explicit. |

The 55 awaited or async-failure expressions below retain their exact
match form. This avoids changing temporary destruction boundaries across
await/return or body/worker handling after the previously accepted
resource-lifetime and Edition review. No new lock defect is asserted.

| File | Lines | Count |
| --- | --- | ---: |
| web/src/achievement_consumer.rs | 13 | 1 |
| web/src/auth.rs | 502 | 1 |
| web/src/auth/account_home.rs | 38,42,46,55,61 | 5 |
| web/src/auth/admin_entry/sessions.rs | 204 | 1 |
| web/src/auth/admin_mail_cost/activation.rs | 378 | 1 |
| web/src/auth/admin_s3.rs | 71 | 1 |
| web/src/auth/author_book_page.rs | 67 | 1 |
| web/src/auth/batch_checkout_browser.rs | 311,374 | 2 |
| web/src/auth/book_likes.rs | 109,122 | 2 |
| web/src/auth/book_origin_metadata.rs | 294,305 | 2 |
| web/src/auth/book_registration_http.rs | 31,40,44 | 3 |
| web/src/auth/chapter_thanks.rs | 97 | 1 |
| web/src/auth/checkout_browser.rs | 159 | 1 |
| web/src/auth/continuation_stats.rs | 50,89 | 2 |
| web/src/auth/direct_swap_browser.rs | 125 | 1 |
| web/src/auth/layer_routes/layer_create.rs | 64 | 1 |
| web/src/auth/library_actions.rs | 125 | 1 |
| web/src/auth/library_page.rs | 24,59,63 | 3 |
| web/src/auth/moderation_books.rs | 353 | 1 |
| web/src/auth/moderation_covers.rs | 230,238,307 | 3 |
| web/src/auth/moderation_registration.rs | 246 | 1 |
| web/src/auth/package_covers.rs | 189 | 1 |
| web/src/auth/private_reader.rs | 58 | 1 |
| web/src/auth/profile_http.rs | 116,144 | 2 |
| web/src/auth/public_profile.rs | 61,71 | 2 |
| web/src/auth/purchased_library.rs | 50 | 1 |
| web/src/auth/session_security.rs | 45,92 | 2 |
| web/src/auth/text_issues.rs | 82 | 1 |
| web/src/author_chapter_http.rs | 353 | 1 |
| web/src/author_chapter_http/chapter_import.rs | 181 | 1 |
| web/src/author_chapter_http/schedule.rs | 45 | 1 |
| web/src/author_cover_http/package_cover.rs | 99 | 1 |
| web/src/cover_cdn_lifecycle.rs | 84 | 1 |
| web/src/flow_exposure/client.rs | 94 | 1 |
| web/src/lib.rs | 299 | 1 |
| web/src/recommendation_http/admin.rs | 181 | 1 |
| web/src/recommendation_http/decorate.rs | 146 | 1 |
| web/tests/free_author_s3_pg/traffic.rs | 76 | 1 |

The following 21 synchronous composite/long expressions remain OPEN
for 05B: compare full source contexts and decide individually, including
paired version IDs, financial commands, guest policy, encrypted profile,
chapter authoring and long HTTP rendering. Do not count as retained or
corrected until reviewed against the next source candidate.

| File | Lines | Count |
| --- | --- | ---: |
| web/src/auth.rs | 562 | 1 |
| web/src/auth/admin_mail_cost/mod.rs | 355 | 1 |
| web/src/auth/book_origin_metadata/guest_reading.rs | 80 | 1 |
| web/src/auth/checkout.rs | 79,106 | 2 |
| web/src/auth/checkout/batch.rs | 62,80 | 2 |
| web/src/auth/checkout_browser.rs | 177 | 1 |
| web/src/auth/complete_chapter.rs | 72 | 1 |
| web/src/auth/direct_swap_browser.rs | 237 | 1 |
| web/src/auth/moderation_book_history.rs | 174,185 | 2 |
| web/src/auth/private_reader.rs | 54 | 1 |
| web/src/author_chapter_http.rs | 198,206,455 | 3 |
| web/src/author_chapter_http/paid_editor.rs | 94 | 1 |
| web/src/author_chapter_images.rs | 297 | 1 |
| web/src/flow_exposure/report.rs | 125 | 1 |
| web/src/operator_traces.rs | 210 | 1 |
| web/src/public_reader_http.rs | 329 | 1 |

Cumulative original Syntax/API queue across 01 through 05A:
342/892 classified; 93 proposed corrections (9 accepted; 84 pending),
249 intentionally retained; 550 outstanding (21 manual_let_else and
529 missing_const_for_fn). Expected standalone Syntax/API count 839,
and 799 after all prepared fixes, subject to fresh compiler evidence.
Separate from pending #1714, #1717 and #1718; reconcile documentation
and any source overlap before combined acceptance. No deployment.

## Syntax/API: complete early-return review (RUST-SYNTAX-05B)

Recheck the 21 open composite synchronous expressions in 05A against
their exact original source blocks on main 7abf2f70 and candidate
cdbb95e3. Every selected block matched exactly once in the candidate.
18 more proposed let-else conversions in 13 Rust paths; three retained.

| File (relative to crates/web/src/) | Original lines | Count | Decision |
| --- | --- | ---: | --- |
| auth.rs | 562 | 1 | paired checked IDs, same 404 |
| auth/book_origin_metadata/guest_reading.rs | 80 | 1 | same guest policy and 400 |
| auth/checkout.rs | 79,106 | 2 | same key/command, 422 |
| auth/checkout/batch.rs | 62,80 | 2 | same key and paired offer IDs, 422 |
| auth/checkout_browser.rs | 177 | 1 | same command and 422 |
| auth/complete_chapter.rs | 72 | 1 | same checked chapter/version IDs and 404 |
| auth/direct_swap_browser.rs | 237 | 1 | same idempotency key and 422 |
| auth/moderation_book_history.rs | 174,185 | 2 | same filters and cursor, 400 |
| auth/private_reader.rs | 54 | 1 | same checked version IDs and 404 |
| author_chapter_http.rs | 198,206,455 | 3 | same access/price/save request and 400 |
| author_chapter_http/paid_editor.rs | 94 | 1 | same paid request and optional response |
| flow_exposure/report.rs | 125 | 1 | same query and secure 400 |
| public_reader_http.rs | 329 | 1 | same checked IDs and private 404 |

Retain auth/admin_mail_cost/mod.rs:355 (explicit seal result and
secret-bearing construction); author_chapter_images.rs:297 (nested
checked identifier return within struct construction); operator_traces.rs:210
(explicit long HTML error response). These are conservative readability
and scope choices, not identified security defects.

All 138 original manual_let_else coordinates are now classified:
62 proposed removals, 76 retained. Prefer the conservative synchronous
candidate #1721 over overlapping #1720. Do not separately accept its
transaction, async or temporary-scope changes: the 73 earlier retained
sites remain intentionally untouched. The two #1718/#1719 method-reference
candidates are also alternatives, not additive. Corrected #1719 retains
the original observation-clock closure after the ordering architecture
test rejected the rewrite; 13 proposed removals, 66 retained.

Original Syntax/API queue: 363/892 classified; 110 proposed removals
(9 in main, 101 pending); 253 intentionally retained; 529 outstanding,
all missing_const_for_fn. Standalone expected syntax count 821; combined
expected 782, subject to fresh compiler evidence. Historical intermediate
totals above are superseded by this accounting. No additional queries,
await conversions, policy, permissions, schema, dependencies, assertions,
or deployment changes. Existing tests unchanged. Local compiler/rustfmt
unavailable. Full exact-head CI and all three advisory profiles required.

## Syntax/API consolidated acceptance (02 through 05)

Freeze main 7abf2f70fd5eccce4471480f8b882b97f4c0d014 and integrate exact
source heads #1714 e9e4d67, #1717 1d29048, #1719 85ede91 and #1721 462c541.
74 distinct paths, including 72 Rust paths and two documentation paths.
There is no Rust overlap. Copy all 73 non-shared blobs by SHA, preserve
all four append-only audit sections in order and all four source heads
as parents. #1718 and #1720 are alternative implementations, not additive:
retain the original telemetry observation-clock closure and all 73 earlier
scope-sensitive match expressions; do not incorporate alternate edits or
weaken architecture tests. Keep source/alternative PRs until acceptance.
Individual successful advisory audits are not combined functional evidence.
Require exact combined full integration, REC, repository rules, relevant
advisory checks and all three modernization profiles before merge.
Cumulative original Syntax/API queue: 363/892 classified; 110 proposed
removals (9 accepted; 101 pending), 253 retained, 529 outstanding
missing_const_for_fn. Combined expected syntax/API count 782; verify
actual diagnostic count, cargo exit, and new coordinates, not only status.
No runtime performance claim, no policy or dependency change, no deployment.

## Syntax/API: stable const mappings (RUST-SYNTAX-06A)

See [const review](rust-syntax-06a.md): first 20/529 original
missing_const_for_fn coordinates, six proposed changes and 14
intentional retentions. Five tests exercise const evaluation and
exact existing mappings. Standalone expected syntax/API 877;
fresh compiler and integration evidence required.

## Syntax/API: stable domain const contracts (RUST-SYNTAX-06B)

See [domain const review](rust-syntax-06b.md): 46 Accounts,
Contracts and Discussions candidates, 16 proposed corrections,
30 intentional retentions, eight compile-time evaluation tests.
Cumulative 66/529 const candidates reviewed with 06A.

## Const-function consolidated acceptance (06A and 06B)

Accepted #1714 on main 506f5259eaca2950acc5f2326ffe77aa11a6e439;
exact tested tree bea2cf6b823e547b85903adf624c2a62c6043a0a.
Integration 25/25, five workflows successful; Production audit
48520965357, artifact 16393140690, syntax/API 782, missing_const_for_fn
529, numeric 413, memory/work 69, resource lifetime 38, cargo exit 0.

Integrate original #1722 a58e243a and #1724 01296253. No overlap in
Rust paths with one another or accepted main. 16 distinct paths total:
13 Rust files and three documentation files. Copy all non-shared
source blobs by SHA, except the exact test-module relocation in
image_pipeline/validate.rs. The #1722 image and demo Clippy gates
rejected items_after_test_module; move its unchanged const MIME-label
test module after the final production item. Do not suppress the lint
or change image container checks. #1724 passed all four workflows and
25/25 Integration CI before consolidation. Preserve both audit documents,
all main changes, and both source heads as parents.

66/529 original const candidates classified: 22 proposed removals,
44 retained. Original overall syntax queue 429/892 classified; 132
proposed removals (110 accepted; 22 pending), 297 retained, 463 open.
Expected combined Production syntax/API 760, const 507; actual counts
require fresh complete compiler evidence. Const qualification enables
compile-time calls; no guaranteed runtime acceleration or new policy.
Require exact combined full Integration CI, repository rules and three
advisory profiles; no local compiler verification or deployment.

## Syntax/API: stable search and traffic mappings (RUST-SYNTAX-06C)

See [const review](rust-syntax-06c.md): 74 original Social, Search,
and Traffic behavior candidates, eight proposed removals, 66
intentional retentions, six const-evaluation regression tests.
Also review and retain two new eligible runtime policy functions.
Accepted 06AB audit confirms 762 syntax/API and 509 const warnings.
Cumulative 140/529 original const candidates reviewed; 389 remain.

## Syntax/API: Mail review and 06C consolidation (RUST-SYNTAX-06D)

See [Mail and consolidation evidence](rust-syntax-06d.md). Retain
all 33 original Mail candidates; combine #1726 and #1727 using the
latter's six exact Rust blobs, with eight const conversions. Withdraw
the two redundant runtime URL getter proposals. Original const queue
173/529 classified; 30 proposed removals (22 accepted), 143 retained,
356 outstanding. Overall 536/892 classified, 132 accepted, eight
pending, 396 retained, 356 open; two new policy retentions separate.
Actual baseline 762 syntax/API, 509 const; expected 754/501. Require
fresh exact-head CI and audit. No deployment.

## Syntax/API: recommendation and reading wire labels (RUST-SYNTAX-06E)

See [review evidence](rust-syntax-06e.md). 84 original candidates,
nine proposed removals, 75 retained. Eight exact const-initializer
tests for stable labels; no policy or resource changes. The #1726
advisory audit reports 755 syntax/API and 502 const candidates
(eight removed, new mutable record_flow retained separately).
Through pending 06C/D and 06E: 620/892 original syntax sites reviewed,
149 proposed (132 accepted), 471 retained, 272 outstanding.
Reconcile append-only audit index with #1726 before integration.
No deployment; require exact combined CI and audit.

## SYNTAX-06E synchronization

Accepted #1726 and #1727 in main f5b5a8b89eb2d8182db470ea98ca440b5564f511.
Integration 25/25, five workflows successful, exact Production artifact
16404062435: syntax/API 755, const 502. Retain newly eligible record_flow.
All nine non-index blobs of #1728 preserved exactly. No Rust overlap.
Cumulative original 620/892 classified; 140 accepted, nine pending,
471 retained, 272 outstanding. Expected combined 746/493, subject to
fresh exact-head CI and audit. No deployment.

## Syntax/API: Commerce and Storage representation labels (RUST-SYNTAX-06F)

See [review evidence](rust-syntax-06f.md). 105 original candidates:
seven proposed removals, 98 retained. Six const-initializer regression
tests cover unchanged paid-term, audit, object and namespace labels.
Through pending 06E and 06F: 725/892 original syntax sites classified,
156 proposed (140 accepted), 569 retained, 167 outstanding. Three new
policy/state candidates retained separately. 06E audit 746 syntax/API,
493 const; combined forecast 739/486. Reconcile index with #1728 before
integration. Require exact combined CI and audit. No deployment.

## SYNTAX-06F synchronization

Accepted #1728 on main b4081b20e3889a9fbddcfc8b00585eba65d753ef.
Integration 25/25, five workflows successful, exact Production artifact
16407426381: syntax/API 746, const 493. The standalone 06F audit confirmed
seven expected removals (syntax 748, const 495 on its old base).
Apply the exact CI rustfmt correction in admin_reader_audit.rs and
preserve all other non-index blobs of #1729. No Rust overlap.
Cumulative original 725/892 classified; 149 accepted, seven pending,
569 retained, 167 outstanding. Expected combined 739/486, subject to
fresh exact-head CI and audit. No deployment.

## Syntax/API: Books representation labels (RUST-SYNTAX-06G)

See [review evidence](rust-syntax-06g.md). 55 Books candidates:
seven proposed removals, 48 retained. Six const-initializer regression
tests (three new, three strengthened). Accepted #1728: syntax/API 746,
const 493. Through pending 06F and 06G: 780/892 original syntax sites
classified; 149 accepted, 14 pending, 617 retained, 112 outstanding.
Three new candidates retained separately. Combined forecast 732/479.
Reconcile audit index with #1729 before integration. No deployment.

## Final isolated HTTP comparison (07)

See [final benchmark evidence](rust-modernization-07-http-comparison.md)
for the completed 27-stage comparison, all measurements and limitations.
Syntax/API baseline 892 at the benchmark snapshot; subsequent
RUST-SYNTAX-01 is preserved above.

## SYNTAX-06F/G consolidated checkpoint

Accepted #1728 on main b4081b20, exact tested tree; Integration 25/25,
five workflows SUCCESS. Production audit 48548467675 artifact
16407426381 confirms syntax/API 746, missing_const_for_fn 493.
Original #1729 preflight failed on a single rustfmt hunk; corrected
head 99a97f1d has the exact CI formatting correction, with all assertions
preserved. Books review independently reconciled against the same
Production artifact: all 55 signatures match the original queue.
Select #1730's seven conversions rather than the alternative eight;
retain TeamPeriod::days as reporting-duration policy.
Consolidate exact source/evidence blobs from #1729 and #1730,
plus the already tested documentation-only #1716 HTTP comparison.
No Rust path overlap. Preserve each source head as a commit parent.
Original const queue 417/529 classified: 53 proposed (39 accepted,
14 pending), 364 retained, 112 outstanding. Overall 780/892 classified,
163 proposed (149 accepted, 14 pending), 617 retained, 112 outstanding.
Three new policy/state candidates retained outside original denominator.
Forecast syntax/API 732, const 479, subject to new compiler evidence.
The prior benchmark evidence is historical and does not measure these
const changes. Require full integration, applicable advisory workflows,
repository rules and three audit profiles on the exact combined tree.
No deployment. Next: Web, 112 original const candidates.

## Syntax/API: final Web const review (RUST-SYNTAX-06H)

See [Web const review](rust-syntax-06h.md): all 112 original Web
candidates, five proposed removals and 107 intentional retentions.
Original const queue 529/529 classified; overall 892/892 classified.
Accepted actual syntax/API 732, const 479. Expected final 727/474,
including three separately reviewed new candidates. Require full
exact-head CI and audit before closing the category. No deployment.

## Accepted Syntax/API closure and residual review (RUST-MODERN-08A)

Accepted #1731, main 79871342, full Integration 25/25 and audit 4/4.
Production artifact 16412467878 confirms syntax/API 727, const 474.
All 892 original syntax sites classified and 168 removals accepted;
724 retained plus three new intentional retentions. Five targeted
categories 2418 -> 1247, net -48.43%. See [residual review](rust-modernization-08a.md)
for the 5006-other-warning inventory and first 38 individual reviews:
two proposed dead collection removals, 36 retained. Exact CI required.
No deployment or runtime gain claim.

## Residual computation and API review (RUST-MODERN-08B)

See [review evidence](rust-modernization-08b.md): 26 additional
individual sites, 12 proposed removals and 14 retained. #1733 audit
confirms both unread collections removed (other 5004, total 6251).
Original residual queue 64/5006 reviewed, 14 proposed, 50 retained,
4942 outstanding. Combined forecast other 4992; fresh full CI required.
No deployment.

## Returned-value contracts and residual triage (RUST-MODERN-08C)

See [review evidence](rust-modernization-08c.md): 75 additional
diagnostics classified, including 18 returned-value contracts and
15 overlapping must_use_candidate diagnostics. 45 proposed removals,
30 retained; cumulative 139/5006 reviewed, 59 proposed, 80 retained.
#1733 accepted on main 62f15aac; #1734 Production audit confirms
other 4992 and total 6239, functional acceptance still pending.
Combined forecast other 4947; fresh exact-tree CI required.
No deployment.

## Risk-based end of bulk Rust modernization

See [exit decision and handoff](rust-modernization-exit.md). Owner-approved
stop to bulk lint cleanup; historical #1735 audit confirms other 4947,
total 6194. Reconcile latest main and exact rustfmt correction, require
full CI. Continue security, reliability (#886), fuzzing, measured
performance and architecture, not warning quotas. No deployment.
