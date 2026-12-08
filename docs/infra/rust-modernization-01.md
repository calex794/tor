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
