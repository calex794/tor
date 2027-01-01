# PERF-STATIC-14 — compiler-aware performance pilot

Refs ALG-00 #1244, PERF-01 #882, existing QUALITY-AUDIT and PERF-STATIC.
Baseline 4327f4093ff94a991599c5583ebc03e89d31a264. The existing stable
workspace Clippy and S3-enabled web Clippy remain mandatory and unchanged.
Use the existing independently triggered quality-audit workflow. No
production code, migration, lockfile, release configuration or deployment.

## Scope and evidence

- Clippy: the repository's exact stable toolchain; eight selected extra lints
  for allocation, copies, argument sizes and large futures/stack arrays.
  Compile the library targets of tor-storage, tor-imports, tor-ingest and
  tor-recommendations with all their features enabled. Check the lint catalog
  and positive/negative control before scanning. Retain compiler JSON,
  primary locations, exact package IDs, selected lint counts, compiler version,
  and non-fresh library artifact evidence. Other target kinds, features of
  tor-web, disabled cfg branches, and runtime costs are outside this pilot.
- RAPx: v0.10.0, immutable commit 2980d967097f8ad7d8652186c0825476ab207afe,
  nightly-2026-11-23 and Z3 5.5.0 checksum from the upstream verification job.
  Independent Ubuntu 26.04 runner; no replacement of the stable toolchain.
  Run the exact upstream bounds_len control (one proved bound, negatives).
  Scan the same four library targets separately, default features only.
  Require a nonempty Functions checked counter and consistent statistics
  from exactly one primary-library analyzer process for each invocation.
  Do not claim coverage from a Cargo exit code alone. Record any MSRV,
  analyzer build, solver, timeout or feature compatibility failure as
  INCOMPLETE. Never use --ignore-rust-version to manufacture a pass.

Use immutable git archive, separate tool/control/product targets, no
persisted checkout credentials, two build jobs, locked dependencies and
offline Cargo analysis after dependency fetch. Compiler build scripts can
execute on these disposable runners; Cargo offline is not OS network isolation.
Report exit and wall-clock time. Jobs are advisory and bounded to 45 minutes;
raw reports retained for seven days. An artifact or green parent workflow
is not evidence that both tools completed; check each status.txt and
control/report.

## Acceptance and next work

1. Parser regressions: missing/nonfresh compiler artifacts, failed build,
   unknown lint, wrong package, wrong control location, missing/inconsistent
   RAPx stats, unexpected duplicate process and analyzer errors.
2. Actual CI: record exact tested merge SHA and tool versions, controls and
   per-package coverage. Review findings in source; neither heuristic
   warnings nor a proved redundant check justify changing safety code.
3. Dylint follows as a separate narrow pilot: v6.8.0 stock lints pin
   nightly-2026-11-12, so validate compiler and TOR MSRV compatibility before
   writing custom rules. Use typed clone/guard examples with positive and
   negative controls, not another mandatory workflow.
4. CodeQL: extend the existing security audit with separate advisory
   project queries (SQLx/S3 call chains and resource lifetimes). Preserve
   existing security-extended suite and artifact privacy. After calibration,
   map nonduplicate rules into PERF-STATIC and compare findings on exact
   base/head. No automatic rewrites, blanket suppression, or throughput claim.

References:
- https://doc.rust-lang.org/stable/clippy/usage.html
- https://github.com/safer-rust/RAPx/tree/2980d967097f8ad7d8652186c0825476ab207afe
- https://github.com/trailofbits/dylint/releases/tag/v6.8.0
