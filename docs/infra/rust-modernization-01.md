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
