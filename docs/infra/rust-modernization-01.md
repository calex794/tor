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
